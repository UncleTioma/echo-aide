//! The program behind the idle music widget: which installed ones are players, what a click does,
//! and what room the widget takes while nothing plays.

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::apps::{button_for_identity, normalise_exe, AppGroup, Identity, WindowId};
use crate::catalog::{self, base_name, ext_lower, Launch, RawScan};
use crate::hub::PlayerChoice;
use crate::i18n::{tr, tr_args};
use crate::settings::BarLayout;

/// The widget's id, and its place in `BarLayout::items`: `player` and `hide_idle`.
const MUSIC: &str = "music";
/// Saved instead of a player: the widget opens nothing and does not ask.
const NOTHING: &str = "none";
const ECHO: &str = "echo";
const APPS_FOLDER: &str = r"shell:AppsFolder\";

/// An installed program that can be chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Player {
    pub name: String,
    /// What the shell opens: a shortcut or `shell:AppsFolder\<id>`.
    pub target: String,
    /// How its running window is known; empty when unknown.
    pub exe: String,
    pub aumid: String,
}

// ---- settings ----

/// Migrates a legacy 0.52 bar music player choice out of `bar_layout.items["music"]["player"]`.
pub fn take_bar_player(layout: &mut BarLayout) -> Option<PlayerChoice> {
    let item = layout.items.get_mut(MUSIC)?;
    let saved = item.remove("player")?;
    if item.is_empty() {
        layout.items.remove(MUSIC);
    }
    if saved.as_str() == Some(NOTHING) {
        return Some(PlayerChoice::Nothing);
    }
    if saved.as_str() == Some(ECHO) || saved.get("kind").and_then(Value::as_str) == Some(ECHO) {
        return Some(PlayerChoice::Unset);
    }
    let text = |key: &str| saved.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let player = Player { name: text("name"), target: text("target"), exe: text("exe"), aumid: text("aumid") };
    (!player.name.is_empty() && !player.target.is_empty()).then_some(PlayerChoice::App(player))
}

/// "Hide when nothing is playing".
pub fn hides_idle(layout: &BarLayout) -> bool {
    layout.items.get(MUSIC).and_then(|m| m.get("hide_idle")).and_then(Value::as_bool).unwrap_or(false)
}

pub fn set_hides_idle(layout: &mut BarLayout, hide: bool) {
    let item = layout.items.entry(MUSIC.into()).or_default();
    if hide {
        item.insert("hide_idle".into(), Value::Bool(true));
    } else {
        item.remove("hide_idle");
        if item.is_empty() {
            layout.items.remove(MUSIC);
        }
    }
}

// ---- the widget ----

/// The room the music widget takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Room {
    /// The card of its variant.
    #[default]
    Card,
    /// One square button.
    Button,
    Hidden,
}

/// Edit mode always shows the widget, so that it can be moved or removed.
pub fn room(playing: bool, hides_idle: bool, editing: bool) -> Room {
    match () {
        () if playing => Room::Card,
        () if hides_idle && !editing => Room::Hidden,
        () => Room::Button,
    }
}

/// Name and tooltip of the idle bar widget.
pub fn idle_name(choice: &PlayerChoice, starting: bool) -> String {
    match choice {
        PlayerChoice::App(p) => app_action_name(&p.name, starting),
        PlayerChoice::Nothing => tr("Music").into(),
        PlayerChoice::Unset => tr("Choose a music player").into(),
    }
}

/// Name of the click target when something is playing.
pub fn playing_name(choice: &PlayerChoice, starting: bool) -> String {
    match choice {
        PlayerChoice::App(p) => app_action_name(&p.name, starting),
        PlayerChoice::Unset | PlayerChoice::Nothing => tr("Show player window").into(),
    }
}

fn app_action_name(name: &str, starting: bool) -> String {
    let key = if starting { "Opening {name}…" } else { "Open {name}" };
    tr_args(key, &[("name", name)])
}

/// How long a vanished session keeps its card: players drop it for a moment between tracks.
pub const GRACE: Duration = Duration::from_secs(3);

/// Whether the session is gone for good.
#[derive(Clone, Copy, Debug, Default)]
pub struct Absence(Option<Instant>);

impl Absence {
    /// The session is there again.
    pub fn end(&mut self) {
        self.0 = None;
    }
    pub fn begin(&mut self, now: Instant) {
        self.0.get_or_insert(now);
    }
    /// True once, when the grace is over.
    pub fn over(&mut self, now: Instant) -> bool {
        self.wait(now) == Some(Duration::ZERO) && self.0.take().is_some()
    }
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.0.map(|since| (since + GRACE).saturating_duration_since(now))
    }
}

// ---- a click ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// No player is chosen: ask.
    Choose,
    /// It runs already.
    Show(WindowId),
    Start,
    /// Started a moment ago, its window is still to come.
    Wait,
    /// The widget opens nothing by choice.
    Nothing,
}

pub fn click(choice: &PlayerChoice, groups: &[AppGroup], playing_app: Option<&str>, starting: bool) -> Click {
    match choice {
        PlayerChoice::App(p) => match window(p, groups) {
            Some(id) => Click::Show(id),
            None if starting => Click::Wait,
            None => Click::Start,
        },
        PlayerChoice::Unset => match playing_app {
            Some(app_id) => playing_window(app_id, groups).map_or(Click::Nothing, Click::Show),
            None => Click::Choose,
        },
        PlayerChoice::Nothing => {
            playing_app.and_then(|app_id| playing_window(app_id, groups)).map_or(Click::Nothing, Click::Show)
        }
    }
}

/// The window of the currently playing session, if found among running groups.
pub fn playing_window(playing_app_id: &str, groups: &[AppGroup]) -> Option<WindowId> {
    let ids: Vec<_> = groups.iter().map(|g| (g.identity.aumid.as_str(), g.identity.exe_path.as_str())).collect();
    crate::bar_actions::match_player(playing_app_id, &ids).and_then(|i| groups[i].windows.first()).map(|w| w.id)
}

/// The player's window, if it has one.
pub fn window(p: &Player, groups: &[AppGroup]) -> Option<WindowId> {
    let identity = |aumid: &str| Identity { exe_path: p.exe.clone(), aumid: aumid.into(), ..Identity::default() };
    // Installers name some shortcuts otherwise than the program names its windows.
    let found = [p.aumid.as_str(), ""]
        .into_iter()
        .filter_map(|aumid| button_for_identity(groups, &identity(aumid)))
        .find(|&i| !groups[i].windows.is_empty())
        .or_else(|| groups.iter().position(|g| !g.windows.is_empty() && starts(&p.exe, &g.identity.exe_path)))?;
    groups[found].windows.first().map(|w| w.id)
}

/// Whether `exe` is a small starter of `running`: `Tidal\TIDAL.exe` for `Tidal\app-2.38\TIDAL.exe`.
fn starts(exe: &str, running: &str) -> bool {
    let (exe, running) = (normalise_exe(exe), normalise_exe(running));
    let Some((dir, file)) = exe.rsplit_once('\\') else { return false };
    running
        .strip_prefix(dir)
        .and_then(|rest| rest.strip_prefix("\\app-"))
        .and_then(|rest| rest.split_once('\\'))
        .is_some_and(|(_, name)| name == file)
}

/// Whether the target can still be opened. `linked` is where a shortcut leads now, `exists` asks
/// the disk, `apps` lists the ids of the Start menu's apps folder.
pub fn installed(target: &str, linked: &str, exists: impl Fn(&str) -> bool, apps: impl Fn() -> Vec<String>) -> bool {
    match target.strip_prefix(APPS_FOLDER) {
        Some(id) => {
            let apps = apps();
            // No list at all: the shell did not answer, so let it try.
            apps.is_empty() || apps.iter().any(|a| a.eq_ignore_ascii_case(id))
        }
        None => exists(target) && (linked.is_empty() || exists(linked)),
    }
}

// ---- finding ----

/// A player people have: the names its Start menu entry goes by, and the ids Windows knows it by
/// whatever the language (a package family, or the whole id of a desktop program).
struct Known {
    names: &'static [&'static str],
    ids: &'static [&'static str],
}

const fn known(names: &'static [&'static str], ids: &'static [&'static str]) -> Known {
    Known { names, ids }
}

/// In the order they are offered. Names are compared whole, so helpers and lookalikes stay out.
/// The web apps a browser installs come with the same names.
const PLAYERS: &[Known] = &[
    known(&["spotify", "spotify music"], &["spotifyab.spotifymusic_zpdnekdrzrea0"]),
    known(&["deezer", "deezer music"], &["deezer.62021768415af_q7m17pa7q8kj0"]),
    known(&["apple music", "apple music preview"], &["appleinc.applemusicwin_nzyj5cx40ttqa"]),
    known(&["youtube music", "youtube music app", "youtube music desktop app"], &[]),
    known(&["tidal", "tidal music"], &["wimpmusic.27241e05630ea_kn85bz84x7te4"]),
    known(&["amazon music"], &["amazonmobilellc.amazonmusic_kc6t79cpj4tp0"]),
    known(&["qobuz"], &[]),
    known(&["soundcloud"], &[]),
    known(&["foobar2000", "foobar2000 (x64)"], &[]),
    known(&["aimp"], &[]),
    known(&["winamp"], &[]),
    known(&["musicbee"], &[]),
    known(&["vlc", "vlc media player", "vlc uwp"], &["videolan.vlc_paz6r1rewnh0a"]),
    known(&["media player", "windows media player", "groove music"], &["microsoft.zunemusic_8wekyb3d8bbwe"]),
    known(&["windows media player legacy"], &["microsoft.windows.mediaplayer32"]),
    known(&["itunes"], &["appleinc.itunes_nzyj5cx40ttqa"]),
];

/// The place in the table, and whether only the name says so.
fn rank(p: &Player) -> Option<(usize, bool)> {
    let name = p.name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let id = p.target.strip_prefix(APPS_FOLDER).unwrap_or(&p.aumid).to_lowercase();
    let id = id.split('!').next().unwrap_or_default();
    let by_id = PLAYERS.iter().position(|k| k.ids.contains(&id)).map(|i| (i, false));
    by_id.or_else(|| PLAYERS.iter().position(|k| k.names.contains(&name.as_str())).map(|i| (i, true)))
}

/// The known players among `apps`, one entry each, in the table's order.
pub fn players(apps: &[Player]) -> Vec<Player> {
    let mut found: Vec<((usize, bool), &Player)> = apps.iter().filter_map(|p| Some((rank(p)?, p))).collect();
    found.sort_by_key(|f| f.0);
    found.dedup_by_key(|f| f.0 .0);
    found.into_iter().map(|f| f.1.clone()).collect()
}

/// The programs of the Start menu, by name. `raw` holds the shortcuts and the apps folder.
pub fn apps(raw: &RawScan) -> Vec<Player> {
    let mut out: Vec<Player> = catalog::merge(raw, &|_| false)
        .into_iter()
        .filter_map(|e| {
            let (target, exe) = match e.launch {
                Launch::Shortcut { path, target } if ext_lower(&path) == ".lnk" => (path, target.unwrap_or_default()),
                Launch::AppsFolder { app_id } => (format!("{APPS_FOLDER}{app_id}"), String::new()),
                _ => return None,
            };
            let same = |(name, _): &&(String, String)| name.trim().eq_ignore_ascii_case(&e.name);
            let aumid = match target.strip_prefix(APPS_FOLDER) {
                Some(id) => id.to_string(),
                None => raw.apps_folder.iter().find(same).map(|a| a.1.clone()).unwrap_or_default(),
            };
            // A web app's shortcut leads to the browser, which is not its window.
            let exe = if base_name(&exe).to_lowercase().ends_with("_proxy.exe") { String::new() } else { exe };
            // Ids made of a path say nothing about windows.
            let real = !aumid.contains('\\') && !aumid.starts_with("Microsoft.AutoGenerated.");
            Some(Player { name: e.name, target, exe, aumid: if real { aumid } else { String::new() } })
        })
        .collect();
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Indices of the apps whose name has every word of `query`.
pub fn filter(apps: &[Player], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let fits = |p: &Player| {
        let name = p.name.to_lowercase();
        query.split_whitespace().all(|word| name.contains(word))
    };
    (0..apps.len()).filter(|&i| fits(&apps[i])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Window;
    use crate::catalog::ShortcutRaw;
    use crate::settings::import;

    fn lnk(name: &str, target: &str) -> ShortcutRaw {
        let target = (!target.is_empty()).then(|| target.to_string());
        ShortcutRaw { path: format!(r"C:\SM\{name}.lnk"), target, icon: None }
    }

    fn scan(shortcuts: &[(&str, &str)], folder: &[(&str, &str)]) -> Vec<Player> {
        apps(&RawScan {
            shortcuts: shortcuts.iter().map(|s| lnk(s.0, s.1)).collect(),
            apps_folder: folder.iter().map(|a| (a.0.to_string(), a.1.to_string())).collect(),
            ..RawScan::default()
        })
    }

    fn names(list: &[Player]) -> Vec<&str> {
        list.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn known_players_are_found_by_their_whole_name_in_the_tables_order() {
        let every = [
            "iTunes",
            "Windows Media Player Legacy",
            "Media Player",
            "VLC media player",
            "MusicBee",
            "Winamp",
            "AIMP",
            "foobar2000",
            "SoundCloud",
            "Qobuz",
            "Amazon Music",
            "TIDAL",
            "YouTube Music",
            "Apple Music",
            "Deezer",
            "Spotify",
        ];
        let folder: Vec<_> = every.iter().map(|n| (*n, format!("App.{n}"))).collect();
        let folder: Vec<_> = folder.iter().map(|(n, id)| (*n, id.as_str())).collect();
        let found = players(&scan(&[], &folder));
        assert_eq!(names(&found), every.iter().rev().copied().collect::<Vec<_>>());
    }

    #[test]
    fn helpers_uninstallers_and_lookalikes_are_not_players() {
        let found = scan(
            &[
                ("Spotify helper", r"C:\a\helper.exe"),
                ("Uninstall Spotify", r"C:\a\unins000.exe"),
                ("Spotify Downloader", r"C:\a\sd.exe"),
                ("Spotify Lite Free", r"C:\a\sl.exe"),
                ("My Deezer", r"C:\a\md.exe"),
                ("VLC media player skinned", r"C:\a\vs.exe"),
                ("VLC media player - reset preferences and cache files", r"C:\a\vlc.exe"),
                ("Media Player Classic", r"C:\a\mpc.exe"),
                ("Winamp Detector", r"C:\a\wd.exe"),
                ("AIMP Skin Editor", r"C:\a\ase.exe"),
                ("YouTube", r"C:\a\chrome_proxy.exe"),
            ],
            &[("Spotify Wrapped", "Fake.SpotifyMusic_abc!App")],
        );
        assert_eq!(names(&players(&found)), [] as [&str; 0]);
        assert!(names(&found).contains(&"Media Player Classic"), "still offered under Other app");
    }

    #[test]
    fn a_store_player_is_known_in_any_language_and_listed_once() {
        let found = players(&scan(
            &[("Spotify", r"C:\u\Spotify\Spotify.exe")],
            &[
                ("Медіапрогравач", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
                ("Spotify", "Spotify.Shortcut"),
                ("Windows Media Player", "Some.Thing"),
            ],
        ));
        assert_eq!(names(&found), ["Spotify", "Медіапрогравач"]);
        assert_eq!(
            (found[0].target.as_str(), found[0].exe.as_str()),
            (r"C:\SM\Spotify.lnk", r"C:\u\Spotify\Spotify.exe")
        );
    }

    #[test]
    fn a_web_app_is_known_by_its_id_and_never_taken_for_the_browser() {
        let proxy = r"C:\Google\Chrome\chrome_proxy.exe";
        let found = players(&scan(
            &[("YouTube Music", proxy), ("SoundCloud", proxy)],
            &[("YouTube Music", "Chrome._crx_cinh"), ("SoundCloud", "Chrome._crx_souc")],
        ));
        assert_eq!(names(&found), ["YouTube Music", "SoundCloud"]);
        assert!(found.iter().all(|p| p.exe.is_empty() && p.aumid.starts_with("Chrome._crx_")));
        let browser = group(1, r"C:\Google\Chrome\chrome.exe", "Chrome");
        let ytm = PlayerChoice::App(found[0].clone());
        assert_eq!(click(&ytm, std::slice::from_ref(&browser), None, false), Click::Start);
        let app = group(2, r"C:\Google\Chrome\chrome.exe", "chrome._crx_cinh");
        assert_eq!(click(&ytm, &[browser, app], None, false), Click::Show(2));
    }

    fn group(id: WindowId, exe: &str, aumid: &str) -> AppGroup {
        let identity = Identity { exe_path: exe.into(), aumid: aumid.into(), ..Identity::default() };
        let windows = vec![Window { id, identity: identity.clone(), ..Window::default() }];
        AppGroup { identity, windows, ..AppGroup::default() }
    }

    #[test]
    fn a_click_starts_shows_waits_or_asks() {
        let p = Player {
            name: "Spotify".into(),
            target: r"C:\SM\Spotify.lnk".into(),
            exe: r"C:\u\Spotify\Spotify.exe".into(),
            aumid: "Spotify.Shortcut".into(),
        };
        let app = PlayerChoice::App(p.clone());
        let other = group(3, r"C:\x\notepad.exe", "");
        let vlc = group(9, r"C:\x\vlc.exe", "");
        assert_eq!(click(&PlayerChoice::Unset, &[], None, false), Click::Choose);
        assert_eq!(click(&PlayerChoice::Nothing, &[], None, false), Click::Nothing);
        assert_eq!(click(&PlayerChoice::Unset, std::slice::from_ref(&vlc), Some("vlc.exe"), false), Click::Show(9));
        assert_eq!(click(&PlayerChoice::Nothing, std::slice::from_ref(&vlc), Some("vlc.exe"), false), Click::Show(9));
        assert_eq!(
            click(&PlayerChoice::Unset, std::slice::from_ref(&other), Some("missing.exe"), false),
            Click::Nothing
        );
        assert_eq!(click(&app, std::slice::from_ref(&other), None, false), Click::Start);
        assert_eq!(click(&app, &[other.clone(), vlc.clone()], Some("vlc.exe"), false), Click::Start);
        assert_eq!(click(&app, std::slice::from_ref(&other), Some("vlc.exe"), true), Click::Wait);
        // Its window names itself otherwise than the shortcut, or not at all.
        for aumid in ["", "Spotify.Window"] {
            let own = group(7, r"c:\U\spotify\spotify.EXE", aumid);
            assert_eq!(
                click(&app, &[other.clone(), vlc.clone(), own], Some("vlc.exe"), true),
                Click::Show(7),
                "{aumid}"
            );
        }
        // Pinned but not running: a button without windows.
        let pinned = AppGroup { windows: Vec::new(), ..group(8, &p.exe, "") };
        assert_eq!(click(&app, &[pinned], None, false), Click::Start);

        assert_eq!(idle_name(&PlayerChoice::Unset, false), "Choose a music player");
        assert_eq!(idle_name(&PlayerChoice::Nothing, false), "Music");
        assert_eq!(idle_name(&app, false), "Open Spotify");
        assert_eq!(idle_name(&app, true), "Opening Spotify…");
        assert_eq!(playing_name(&PlayerChoice::Unset, false), "Show player window");
        assert_eq!(playing_name(&PlayerChoice::Nothing, false), "Show player window");
        assert_eq!(playing_name(&app, false), "Open Spotify");
        assert_eq!(playing_name(&app, true), "Opening Spotify…");
    }

    #[test]
    fn a_starter_leads_to_the_version_it_runs() {
        let p = Player { exe: r"C:\u\TIDAL\TIDAL.exe".into(), ..Player::default() };
        assert_eq!(window(&p, &[group(4, r"C:\u\TIDAL\app-2.38.6\TIDAL.exe", "")]), Some(4));
        assert_eq!(window(&p, &[group(4, r"C:\other\app-2.38.6\TIDAL.exe", "")]), None);
        assert_eq!(window(&p, &[group(4, r"C:\u\TIDAL\app-2.38.6\Update.exe", "")]), None);
        assert_eq!(window(&Player::default(), &[group(4, "", "")]), None);
    }

    #[test]
    fn an_uninstalled_player_is_noticed_before_it_is_opened() {
        let disk = |p: &str| p != r"C:\gone.exe" && p != r"C:\gone.lnk";
        let ids = || vec!["SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".to_string()];
        assert!(installed(r"C:\a.lnk", r"C:\a.exe", disk, ids));
        assert!(installed(r"C:\a.lnk", "", disk, ids));
        assert!(!installed(r"C:\a.lnk", r"C:\gone.exe", disk, ids));
        assert!(!installed(r"C:\gone.lnk", "", disk, ids));
        assert!(installed(r"shell:AppsFolder\spotifyab.spotifymusic_zpdnekdrzrea0!spotify", "", |_| false, ids));
        assert!(!installed(r"shell:AppsFolder\Deezer!App", "", |_| true, ids));
    }

    #[test]
    fn a_short_absence_is_forgiven() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut gone = Absence::default();
        assert_eq!((gone.over(at(0)), gone.wait(at(0))), (false, None));
        gone.begin(at(0));
        assert!(!gone.over(at(2_900)));
        gone.end();
        assert!(!gone.over(at(60_000)));
        gone.begin(at(0));
        // Told again that nothing plays: the time still runs from the first notice.
        gone.begin(at(2_000));
        assert_eq!(gone.wait(at(2_000)), Some(Duration::from_secs(1)));
        assert!(gone.over(at(3_000)));
        assert!(!gone.over(at(9_000)), "once");
    }

    #[test]
    fn hides_idle_survives_saving_and_damaged_values_fall_back() {
        let mut layout = BarLayout::default();
        assert!(!hides_idle(&layout));
        set_hides_idle(&mut layout, false);
        assert_eq!(layout, BarLayout::default());
        set_hides_idle(&mut layout, true);
        let text = serde_json::json!({ "bar_layout": layout }).to_string();
        let again = import::parse(&text).settings.bar_layout;
        assert!(hides_idle(&again));
        set_hides_idle(&mut layout, false);
        assert!(!hides_idle(&layout));
        let bad = import::parse(r#"{"bar_layout":{"version":5,"items":{"music":{"player":"x","hide_idle":3}}}}"#);
        assert_eq!(bad.settings.hub_player, PlayerChoice::Unset);
        assert!(!hides_idle(&bad.settings.bar_layout));
        assert!(!bad.settings.bar_layout.items["music"].contains_key("player"));
    }

    #[test]
    fn legacy_bar_player_migrates_with_bar_taking_precedence() {
        let spotify = Player {
            name: "Spotify".into(),
            target: r"C:\SM\Spotify.lnk".into(),
            exe: r"C:\Apps\Spotify.exe".into(),
            aumid: "Spotify.Shortcut".into(),
        };
        let deezer = Player { name: "Deezer".into(), target: r"C:\SM\Deezer.lnk".into(), ..Player::default() };

        // Nothing set.
        let none = crate::settings::parse("{}").0;
        assert_eq!(none.hub_player, PlayerChoice::Unset);

        // Bar only (app + hide_idle preserved, player removed from bar_layout).
        let bar_only = serde_json::json!({
            "bar_layout": {
                "version": 5,
                "items": {
                    "music": {
                        "player": spotify,
                        "hide_idle": true
                    }
                }
            }
        })
        .to_string();
        let parsed = crate::settings::parse(&bar_only).0;
        assert_eq!(parsed.hub_player, PlayerChoice::App(spotify.clone()));
        assert!(hides_idle(&parsed.bar_layout));
        assert!(!parsed.bar_layout.items["music"].contains_key("player"));
        let reencoded = crate::settings::to_json(&parsed);
        assert!(!reencoded.contains("\"player\""));

        // Bar only ("Don't open anything", empty music item removed).
        let bar_nothing = r#"{"bar_layout":{"version":5,"items":{"music":{"player":"none"}}}}"#;
        let parsed = crate::settings::parse(bar_nothing).0;
        assert_eq!(parsed.hub_player, PlayerChoice::Nothing);
        assert!(!parsed.bar_layout.items.contains_key("music"));

        // Hub only (legacy Echo choice clears to Unset without losing other settings).
        let hub_only = r#"{"hub_player":{"kind":"echo"},"hub_name":"Olena"}"#;
        let (parsed, warnings) = crate::settings::parse(hub_only);
        assert!(warnings.is_empty());
        assert_eq!(parsed.hub_player, PlayerChoice::Unset);
        assert_eq!(parsed.hub_name, "Olena");

        // Legacy bar Echo choice migrates to Unset and preserves hide_idle and other settings.
        let bar_echo = r#"{"hub_name":"Olena","hub_player":{"kind":"app","name":"Spotify","target":"C:\\SM\\Spotify.lnk"},"bar_layout":{"version":5,"items":{"music":{"player":"echo","hide_idle":true}}}}"#;
        let (parsed, warnings) = crate::settings::parse(bar_echo);
        assert!(warnings.is_empty());
        assert_eq!(parsed.hub_player, PlayerChoice::Unset);
        assert_eq!(parsed.hub_name, "Olena");
        assert!(hides_idle(&parsed.bar_layout));
        assert!(!parsed.bar_layout.items["music"].contains_key("player"));

        // Both differ: bar wins (app over Echo, and "none" over app).
        let both_app_wins = serde_json::json!({
            "hub_player": { "kind": "echo" },
            "bar_layout": { "version": 5, "items": { "music": { "player": deezer } } }
        })
        .to_string();
        let mut parsed = crate::settings::parse(&both_app_wins).0;
        assert_eq!(parsed.hub_player, PlayerChoice::App(deezer));
        assert!(!parsed.bar_layout.items.contains_key("music"));

        // Once migrated, later changes to hub_player are not overwritten on reload.
        parsed.hub_player = PlayerChoice::Nothing;
        let saved = crate::settings::to_json(&parsed);
        assert_eq!(crate::settings::parse(&saved).0.hub_player, PlayerChoice::Nothing);

        let both_nothing_wins = serde_json::json!({
            "hub_player": PlayerChoice::App(spotify),
            "bar_layout": { "version": 5, "items": { "music": { "player": "none" } } }
        })
        .to_string();
        let parsed = crate::settings::parse(&both_nothing_wins).0;
        assert_eq!(parsed.hub_player, PlayerChoice::Nothing);
        assert!(!parsed.bar_layout.items.contains_key("music"));
    }

    #[test]
    fn the_filter_wants_every_word() {
        let list = scan(&[("Media Player Classic", r"C:\m.exe"), ("Notepad", r"C:\n.exe")], &[]);
        assert_eq!(filter(&list, "").len(), 2);
        assert_eq!(filter(&list, " CLASSIC med"), [0]);
        assert!(filter(&list, "classic note").is_empty());
    }
}
