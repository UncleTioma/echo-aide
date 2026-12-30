//! The work behind the idle music widget: looks for players, loads icons and starts the chosen
//! one, all off the loop thread. What it shows is `popups::PlayerCard`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use echo_core::apps::AppGroup;
use echo_core::catalog::Source;
use echo_core::i18n::tr_args;
use echo_core::music_player::{self as core, Player};
use echo_core::settings::BarLayout;
use echo_platform::icons::{lnk, IconBitmap, IconService, IconSource};
use echo_platform::scan::{scan_sources, ScanOptions};
use echo_platform::uiloop::{post, Event};
use echo_platform::{launcher, warn};
use echo_ui::ImageId;

use super::actions::Images;
use super::popups::{PlayerCard, PlayerMsg};

/// Image ids from here up belong to this module.
const FIRST_IMAGE: u32 = 0xA000_0000;
/// How long a started player may take before a click starts it again.
const STARTING: Duration = Duration::from_secs(8);
const SOURCES: [Source; 2] = [Source::Shortcuts, Source::AppsFolder];

enum Reply {
    Apps(Vec<Player>),
    /// Row icons, in the order asked.
    Rows(Vec<(String, Option<Arc<IconBitmap>>)>),
    Chosen(String, Option<Arc<IconBitmap>>),
    /// The player could not be started.
    Failed(Player, Fail),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fail {
    Missing,
    Start,
}

/// Opens a player; replaced in tests, which must start nothing.
type Launch = fn(&Player) -> Result<(), Fail>;

pub struct Players {
    dir: PathBuf,
    icon_px: u32,
    launch: Launch,
    replies: (Sender<Reply>, Receiver<Reply>),
    started: Option<Instant>,
    /// Targets whose icon was asked for since the chooser opened.
    asked: HashSet<String>,
    loading: bool,
    next_image: u32,
}

fn launch(p: &Player) -> Result<(), Fail> {
    let path = Path::new(&p.target);
    let linked = lnk::read(path).map(|l| l.target).unwrap_or_default();
    let ids = || scan_sources(&ScanOptions::default(), &[Source::AppsFolder]).0.apps_folder.into_iter().map(|a| a.1);
    // Asked first: Windows would answer a dead shortcut with a dialog of its own.
    if !core::installed(&p.target, &linked, |f| Path::new(f).exists(), || ids().collect()) {
        return Err(Fail::Missing);
    }
    launcher::open(&p.target, "", None, false).map_err(|e| {
        warn!("music player: {e}");
        Fail::Start
    })
}

fn icon(icons: &IconService, target: &str, px: u32) -> Option<Arc<IconBitmap>> {
    icons.get(&IconSource::from_target(target), px, true)
}

impl Players {
    pub fn new(dir: &Path, icon_px: u32) -> Players {
        Players {
            dir: dir.into(),
            icon_px,
            launch,
            replies: channel(),
            started: None,
            asked: HashSet::new(),
            loading: false,
            next_image: FIRST_IMAGE,
        }
    }

    fn work(&self, job: impl FnOnce() -> Option<Reply> + Send + 'static) {
        let tx = self.replies.0.clone();
        let spawned = std::thread::Builder::new().name("echo-music-player".into()).spawn(move || {
            if let Some(reply) = job() {
                let _ = tx.send(reply);
                post(Event::WorkerReady);
            }
        });
        if let Err(e) = spawned {
            warn!("music player: {e}");
        }
    }

    /// The layout was read or changed: takes the player it names.
    pub fn follow(&mut self, layout: &BarLayout, card: &mut PlayerCard, images: &mut Images) {
        let chosen = core::chosen(layout);
        card.nothing = core::opens_nothing(layout);
        if chosen == card.chosen {
            return;
        }
        card.icon.take().inspect(|id| drop(images.remove(id)));
        card.chosen = chosen;
        self.started = None;
        card.starting = false;
        if let Some(target) = card.chosen.as_ref().map(|p| p.target.clone()) {
            let (dir, px) = (self.dir.clone(), self.icon_px);
            self.work(move || {
                let bitmap = icon(&IconService::new(&dir, 256 * 1024), &target, px);
                Some(Reply::Chosen(target, bitmap))
            });
        }
    }

    /// The chooser opens; `note` says why when nobody asked for it.
    pub fn opened(&mut self, note: String, card: &mut PlayerCard, images: &mut Images) {
        self.closed(card, images);
        card.note = note;
        self.work(|| {
            let (raw, _) = scan_sources(&ScanOptions::default(), &SOURCES);
            Some(Reply::Apps(core::apps(&raw)))
        });
    }

    /// Nothing of the chooser is kept while it is closed.
    fn closed(&mut self, card: &mut PlayerCard, images: &mut Images) {
        for id in card.icons.values() {
            images.remove(id);
        }
        self.asked.clear();
        let (chosen, icon, starting, nothing) = (card.chosen.take(), card.icon, card.starting, card.nothing);
        *card = PlayerCard { chosen, icon, starting, nothing, ..PlayerCard::default() };
    }

    pub fn start(&mut self, card: &mut PlayerCard) {
        let Some(player) = card.chosen.clone() else { return };
        self.started = Some(Instant::now());
        card.starting = true;
        let launch = self.launch;
        self.work(move || launch(&player).err().map(|why| Reply::Failed(player, why)));
    }

    fn image(&mut self, bitmap: &IconBitmap, images: &mut Images) -> ImageId {
        let id = ImageId(self.next_image);
        // Below the tray's ids.
        self.next_image = if self.next_image == 0xBFFF_FFFF { FIRST_IMAGE } else { self.next_image + 1 };
        images.insert(id, echo_gfx::Image::from_pbgra(bitmap.width, bitmap.height, bitmap.bgra.clone()));
        id
    }

    /// Takes what the threads found. Returns whether the picture changed, and what to say when
    /// the player did not start: the chooser then has to open.
    pub fn receive(&mut self, card: &mut PlayerCard, images: &mut Images, open: bool) -> (bool, Option<String>) {
        let (mut changed, mut failed) = (false, None);
        let replies: Vec<Reply> = self.replies.1.try_iter().collect();
        for reply in replies {
            changed = true;
            match reply {
                Reply::Apps(apps) if open => {
                    card.loaded(core::players(&apps), apps);
                }
                Reply::Rows(rows) => {
                    self.loading = false;
                    for (target, bitmap) in rows {
                        // The chooser was closed and opened again meanwhile.
                        if let Some(b) = bitmap.filter(|_| open && self.asked.contains(&target)) {
                            let id = self.image(&b, images);
                            card.icons.insert(target, id).inspect(|old| drop(images.remove(old)));
                        }
                    }
                }
                Reply::Chosen(target, Some(b)) if card.chosen.as_ref().is_some_and(|p| p.target == target) => {
                    let id = self.image(&b, images);
                    card.icon.replace(id).inspect(|old| drop(images.remove(old)));
                }
                Reply::Failed(player, why) if card.chosen.as_ref() == Some(&player) => {
                    self.started = None;
                    card.starting = false;
                    let name = [("name", player.name.as_str())];
                    failed = Some(match why {
                        Fail::Missing => tr_args("{name} is no longer on this PC", &name),
                        Fail::Start => tr_args("{name} did not start", &name),
                    });
                }
                Reply::Apps(_) | Reply::Chosen(..) | Reply::Failed(..) => {}
            }
        }
        (changed, failed)
    }

    /// Run on every pass: ends "Opening…", drops a closed chooser and asks for the icons of the
    /// rows on screen. `playing`: the music card took the button's place.
    pub fn tick(
        &mut self,
        card: &mut PlayerCard,
        images: &mut Images,
        groups: &[AppGroup],
        open: bool,
        playing: bool,
    ) -> bool {
        let mut changed = false;
        if let Some(since) = self.started {
            let shown = || card.chosen.as_ref().is_some_and(|p| core::window(p, groups).is_some());
            if playing || since.elapsed() >= STARTING || shown() {
                self.started = None;
                card.starting = false;
                changed = true;
            }
        }
        if !open {
            if card.found.is_some() || !card.icons.is_empty() || !card.note.is_empty() {
                self.closed(card, images);
            }
            return changed;
        }
        if self.loading {
            return changed;
        }
        let shown = card.visible().into_iter().map(|r| r.1.target.clone());
        let wanted: Vec<String> = shown.filter(|t| !self.asked.contains(t)).collect();
        if !wanted.is_empty() {
            self.loading = true;
            self.asked.extend(wanted.iter().cloned());
            let (dir, px) = (self.dir.clone(), self.icon_px);
            self.work(move || {
                let icons = IconService::new(&dir, 256 * 1024);
                let load = |target: String| {
                    let bitmap = icon(&icons, &target, px);
                    (target, bitmap)
                };
                Some(Reply::Rows(wanted.into_iter().map(load).collect()))
            });
        }
        changed
    }

    pub fn next_wake(&self) -> Option<Duration> {
        self.started.map(|since| (since + STARTING).saturating_duration_since(Instant::now()))
    }
}

/// The player a row stands for.
pub fn picked(card: &PlayerCard, msg: PlayerMsg) -> Option<Player> {
    let PlayerMsg::Pick(i) = msg else { return None };
    card.list().get(i).map(|p| (*p).clone())
}

/// Made-up players for `--render`: without a choice, or with the first one chosen.
pub fn sample(card: &mut PlayerCard, images: &mut Images, chosen: bool) {
    let player = |name: &str| Player { name: name.into(), target: name.into(), ..Player::default() };
    let found: Vec<Player> = ["Spotify", "Deezer", "YouTube Music", "VLC media player"].map(player).into();
    let colors = [[30, 215, 96], [162, 84, 255], [235, 40, 40], [255, 136, 0]];
    for (n, (p, color)) in found.iter().zip(colors).enumerate() {
        let id = ImageId(FIRST_IMAGE + n as u32);
        images.insert(id, super::sample_icons::dot(color));
        card.icons.insert(p.target.clone(), id);
    }
    if chosen {
        (card.chosen, card.icon) = (Some(found[0].clone()), Some(ImageId(FIRST_IMAGE)));
    }
    card.apps =
        found.iter().cloned().chain(["Calculator", "Notepad", "Paint", "Photos", "Terminal"].map(player)).collect();
    card.found = Some(found);
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::apps::{Identity, Window};

    fn wait(p: &mut Players, card: &mut PlayerCard, images: &mut Images) -> (bool, Option<String>) {
        // The threads answer through a channel: no window loop is needed.
        for _ in 0..500 {
            let got = p.receive(card, images, true);
            if got.0 {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no reply");
    }

    fn players(launch: Launch) -> (Players, PlayerCard, Images) {
        let dir = std::env::temp_dir().join(format!("echo-music-player-{}", std::process::id()));
        let mut p = Players::new(&dir, 24);
        p.launch = launch;
        let player = Player { name: "Deezer".into(), exe: r"C:\d\Deezer.exe".into(), ..Player::default() };
        (p, PlayerCard { chosen: Some(player), ..PlayerCard::default() }, Images::new())
    }

    #[test]
    fn a_player_that_is_gone_or_fails_is_told_about() {
        let cases: [(Launch, &str); 2] = [
            (|_| Err(Fail::Missing), "Deezer is no longer on this PC"),
            (|_| Err(Fail::Start), "Deezer did not start"),
        ];
        for (launch, text) in cases {
            let (mut p, mut card, mut images) = players(launch);
            p.start(&mut card);
            assert!(card.starting && p.next_wake().is_some());
            assert_eq!(wait(&mut p, &mut card, &mut images).1.as_deref(), Some(text));
            assert!(!card.starting && p.next_wake().is_none());
            // Another player was chosen meanwhile: the old one's failure is not news.
            p.start(&mut card);
            card.chosen = None;
            assert_eq!(wait(&mut p, &mut card, &mut images).1, None);
        }
    }

    #[test]
    fn opening_ends_with_the_players_window_or_its_music() {
        let (mut p, mut card, mut images) = players(|_| Ok(()));
        let identity = Identity { exe_path: r"C:\d\Deezer.exe".into(), ..Identity::default() };
        let windows = vec![Window { id: 5, identity: identity.clone(), ..Window::default() }];
        let group = AppGroup { identity, windows, ..AppGroup::default() };
        for (groups, playing, ends) in [(vec![], false, false), (vec![group], false, true), (vec![], true, true)] {
            p.start(&mut card);
            assert_eq!(p.tick(&mut card, &mut images, &groups, false, playing), ends);
            assert_eq!(card.starting, !ends);
        }
        p.start(&mut card);
        p.started = Instant::now().checked_sub(STARTING);
        assert!(p.tick(&mut card, &mut images, &[], false, false) && !card.starting);
    }

    #[test]
    fn choosing_nothing_forgets_the_player() {
        let (mut p, mut card, mut images) = players(|_| Ok(()));
        sample(&mut card, &mut images, true);
        p.start(&mut card);
        let mut layout = BarLayout::default();
        core::choose_nothing(&mut layout);
        p.follow(&layout, &mut card, &mut images);
        assert!(card.nothing && card.chosen.is_none() && card.icon.is_none());
        assert!(!card.starting && p.next_wake().is_none());
        // It outlives the chooser, and from here "not chosen yet" is a change too.
        p.closed(&mut card, &mut images);
        assert!(card.nothing);
        p.follow(&BarLayout::default(), &mut card, &mut images);
        assert!(!card.nothing);
    }

    #[test]
    fn a_closed_chooser_keeps_the_choice_and_frees_the_rest() {
        let (mut p, mut card, mut images) = players(|_| Ok(()));
        sample(&mut card, &mut images, true);
        card.note = "x".into();
        assert_eq!(picked(&card, PlayerMsg::Pick(1)).unwrap().name, "Deezer");
        card.icons.remove("Spotify");
        p.tick(&mut card, &mut images, &[], false, false);
        assert_eq!(card.chosen.as_ref().unwrap().name, "Spotify");
        assert!(card.icon.is_some() && card.found.is_none() && card.icons.is_empty() && card.note.is_empty());
        assert_eq!(images.len(), 1, "the button's own icon");
    }
}
