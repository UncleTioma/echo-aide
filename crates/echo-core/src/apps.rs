//! App buttons of the bar, decided without Windows: which windows count, which button a window
//! belongs to, ordering, pins, attention and click behaviour. The platform layer only supplies facts.

use std::collections::{HashMap, HashSet};

/// Window handle as a number (an `HWND` value).
pub type WindowId = u64;
/// Milliseconds on any monotonic or wall scale; only differences and order matter.
pub type Ms = u64;

// ---------------------------------------------------------------------------------------------
// Which window is a taskbar window
// ---------------------------------------------------------------------------------------------

/// Facts about a top-level window that decide whether it gets a taskbar button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowFacts {
    pub visible: bool,
    pub owned: bool,
    pub tool_window: bool,
    pub app_window: bool,
    pub no_activate: bool,
    pub cloaked: bool,
    pub title: String,
    pub class: String,
}

/// Window classes of the shell itself and of hidden UI hosts; never a button.
const IGNORED_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    // The real window of a UWP app is its ApplicationFrameWindow; a top-level CoreWindow is shell UI.
    "Windows.UI.Core.CoreWindow",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Shell_InputSwitchTopLevelWindow",
];

/// The Alt+Tab rule: visible, not cloaked, titled, and either `WS_EX_APPWINDOW` or
/// (not a tool window, not owned, activatable).
pub fn is_taskbar_window(f: &WindowFacts) -> bool {
    if !f.visible || f.cloaked || f.title.trim().is_empty() {
        return false;
    }
    if IGNORED_CLASSES.contains(&f.class.as_str()) {
        return false;
    }
    f.app_window || (!f.tool_window && !f.owned && !f.no_activate)
}

// ---------------------------------------------------------------------------------------------
// Identity and grouping key
// ---------------------------------------------------------------------------------------------

/// Executables that host other apps' windows; they say nothing about which app a window is.
const HOST_EXES: &[&str] = &["applicationframehost.exe"];

/// Shell experience hosts (Start, Search, quick settings): foreground there is not "an app".
const SHELL_EXPERIENCE_EXES: &[&str] = &["startmenuexperiencehost.exe", "shellexperiencehost.exe", "searchhost.exe"];

/// What we know about the program behind a window. Empty string = unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub exe_path: String,
    /// Explicit or package AppUserModelID.
    pub aumid: String,
    /// Package family name (`Name_hash`) of a packaged app.
    pub package_family: String,
}

pub fn normalise_exe(p: &str) -> String {
    p.trim().replace('/', "\\").to_lowercase()
}

fn base_name(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

fn is_host_exe(p: &str) -> bool {
    let b = base_name(p).to_lowercase();
    HOST_EXES.contains(&b.as_str())
}

/// True for the executables of Start/Search/quick settings.
pub fn is_shell_experience_exe(p: &str) -> bool {
    let b = base_name(p.trim()).to_lowercase();
    SHELL_EXPERIENCE_EXES.contains(&b.as_str())
}

impl Identity {
    /// Package family: explicit, else the part of a packaged AUMID before `!`.
    pub fn family(&self) -> String {
        if !self.package_family.is_empty() {
            return self.package_family.to_lowercase();
        }
        match self.aumid.split_once('!') {
            Some((fam, _)) if fam.contains('_') => fam.to_lowercase(),
            _ => String::new(),
        }
    }

    fn exe(&self) -> String {
        if is_host_exe(&self.exe_path) {
            String::new()
        } else {
            normalise_exe(&self.exe_path)
        }
    }

    /// Stable key: explicit AUMID > package family > normalised exe path; "" when nothing is known
    /// (an elevated window we cannot query, or a bare frame host).
    pub fn key(&self) -> String {
        let aumid = self.aumid.trim();
        if !aumid.is_empty() {
            return format!("aumid:{}", aumid.to_lowercase());
        }
        let fam = self.family();
        if !fam.is_empty() {
            return format!("pkg:{fam}");
        }
        let exe = self.exe();
        if exe.is_empty() {
            String::new()
        } else {
            format!("exe:{exe}")
        }
    }
}

/// The grouping rule. Both AUMIDs known: equal ignoring case (two Store apps in one host exe stay
/// apart, Chrome profiles stay apart). Otherwise the same package family, otherwise the same
/// non-host executable (a `.lnk` without AUMID joins windows that have one).
pub fn same_app(a: &Identity, b: &Identity) -> bool {
    if !a.aumid.is_empty() && !b.aumid.is_empty() {
        return a.aumid.to_lowercase() == b.aumid.to_lowercase();
    }
    let (fa, fb) = (a.family(), b.family());
    if !fa.is_empty() && !fb.is_empty() {
        return fa == fb;
    }
    let (ea, eb) = (a.exe(), b.exe());
    !ea.is_empty() && ea == eb
}

// ---------------------------------------------------------------------------------------------
// Windows, pins, groups
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub id: WindowId,
    pub identity: Identity,
    pub title: String,
    /// Display name supplied by the platform, optional.
    pub app_name: String,
    pub first_seen: Ms,
    /// When the window's program appeared: earliest appearance among the program's windows open
    /// at that time. Keeps the place of a running program when its oldest window closes.
    pub app_since: Ms,
    pub minimized: bool,
    /// The window asked for attention (taskbar flash).
    pub flashing: bool,
    pub is_echo: bool,
}

impl Window {
    fn since(&self) -> Ms {
        if self.app_since != 0 && self.app_since < self.first_seen {
            self.app_since
        } else {
            self.first_seen
        }
    }
}

/// A program pinned to the taskbar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinnedApp {
    pub identity: Identity,
    pub name: String,
    pub launch_target: String,
}

/// One button of the bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppGroup {
    pub key: String,
    pub identity: Identity,
    pub name: String,
    pub launch_target: String,
    pub pinned: bool,
    pub running: bool,
    pub active: bool,
    /// Some window flashes and the group is not in front.
    pub attention: bool,
    pub windows: Vec<Window>,
}

fn unpinned_name(w: &Window) -> String {
    if !w.app_name.is_empty() {
        return w.app_name.clone();
    }
    let b = base_name(&w.identity.exe_path);
    if !b.is_empty() && !is_host_exe(b) {
        let lower = b.to_lowercase();
        return if lower.len() > 4 && lower.ends_with(".exe") { b[..b.len() - 4].to_string() } else { b.to_string() };
    }
    w.title.clone()
}

fn key_or_window(identity: &Identity, first: &Window) -> String {
    let k = identity.key();
    if k.is_empty() {
        format!("hwnd:{}", first.id)
    } else {
        k
    }
}

fn find_group(groups: &[AppGroup], id: &Identity) -> Option<usize> {
    if !id.aumid.is_empty() {
        let want = id.aumid.to_lowercase();
        if let Some(i) = groups.iter().position(|g| g.identity.aumid.to_lowercase() == want) {
            return Some(i);
        }
    }
    groups.iter().position(|g| same_app(&g.identity, id))
}

fn group_since(g: &AppGroup) -> Ms {
    g.windows.iter().map(Window::since).min().unwrap_or(0)
}

/// Builds the bar buttons: pins first in their given order, then running unpinned programs in the
/// order their program appeared (not their oldest window still open). Windows of Echo are skipped.
pub fn group_apps(pins: &[PinnedApp], windows: &[Window], foreground: WindowId) -> Vec<AppGroup> {
    let mut groups: Vec<AppGroup> = Vec::with_capacity(pins.len() + windows.len());
    let mut seen = HashSet::new();
    for p in pins {
        let k = p.identity.key();
        if k.is_empty() || !seen.insert(k.clone()) {
            continue;
        }
        groups.push(AppGroup {
            key: k,
            identity: p.identity.clone(),
            name: p.name.clone(),
            launch_target: p.launch_target.clone(),
            pinned: true,
            ..Default::default()
        });
    }
    let pinned = groups.len();
    let mut ws: Vec<&Window> = windows.iter().filter(|w| !w.is_echo).collect();
    ws.sort_by_key(|w| (w.first_seen, w.id));
    for w in ws {
        let idx = match find_group(&groups, &w.identity) {
            Some(i) => i,
            None => {
                groups.push(AppGroup {
                    key: key_or_window(&w.identity, w),
                    identity: w.identity.clone(),
                    name: unpinned_name(w),
                    ..Default::default()
                });
                groups.len() - 1
            }
        };
        groups[idx].windows.push(w.clone());
    }
    groups[pinned..].sort_by_key(group_since); // stable
    for g in &mut groups {
        g.running = !g.windows.is_empty();
        g.active = g.windows.iter().any(|w| w.id == foreground);
        g.attention = !g.active && g.windows.iter().any(|w| w.flashing);
    }
    groups
}

/// Which button a window belongs to (index into `groups`), if any.
pub fn button_of_window(groups: &[AppGroup], id: WindowId) -> Option<usize> {
    groups.iter().position(|g| g.windows.iter().any(|w| w.id == id))
}

/// Which button a program would join: used for a window that is not tracked yet, or a launch target.
pub fn button_for_identity(groups: &[AppGroup], id: &Identity) -> Option<usize> {
    find_group(groups, id)
}

// ---------------------------------------------------------------------------------------------
// Clicks
// ---------------------------------------------------------------------------------------------

/// What a middle click on a button does (setting).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MiddleClick {
    #[default]
    NewWindow,
    CloseWindow,
}

impl MiddleClick {
    pub fn parse(s: &str) -> MiddleClick {
        match s.trim().to_lowercase().as_str() {
            "close" | "close_window" | "closewindow" => MiddleClick::CloseWindow,
            _ => MiddleClick::NewWindow,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            MiddleClick::NewWindow => "new_window",
            MiddleClick::CloseWindow => "close_window",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickAction {
    /// Start the program (nothing is running, or a new window was asked for).
    Launch,
    Activate(WindowId),
    Minimize(WindowId),
    /// Several windows: show a window list.
    Menu,
    Close(WindowId),
}

/// Left click: launch, toggle one window, or open the window list.
pub fn choose_click(g: &AppGroup, foreground: WindowId) -> ClickAction {
    match g.windows.as_slice() {
        [] => ClickAction::Launch,
        [w] if !w.minimized && w.id == foreground => ClickAction::Minimize(w.id),
        [w] => ClickAction::Activate(w.id),
        _ => ClickAction::Menu,
    }
}

/// Middle click: a new window, or close one (the one in front, else the newest).
pub fn choose_middle_click(g: &AppGroup, setting: MiddleClick, foreground: WindowId) -> ClickAction {
    if g.windows.is_empty() || setting == MiddleClick::NewWindow {
        return ClickAction::Launch;
    }
    let target =
        g.windows.iter().find(|w| w.id == foreground).or_else(|| g.windows.iter().max_by_key(|w| (w.first_seen, w.id)));
    target.map_or(ClickAction::Launch, |w| ClickAction::Close(w.id))
}

// ---------------------------------------------------------------------------------------------
// Tracker: window events → window list, without polling
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEvent {
    Shown,
    /// Hidden or destroyed.
    Hidden,
    Renamed,
    Foreground,
    /// Minimized, restored, cloaked or uncloaked.
    StateChanged,
}

/// A window seen for the first time.
#[derive(Clone, Debug, Default)]
pub struct WindowInfo {
    pub identity: Identity,
    pub app_name: String,
    pub is_echo: bool,
    /// Start time of the owning program (0 unknown): dates windows that existed before we looked.
    pub launched: Ms,
}

/// The OS side of [`Tracker`]. Called on the thread that drives the tracker.
pub trait WindowSource {
    /// Facts of a top-level window; `None` for a child window.
    fn facts(&mut self, id: WindowId) -> Option<WindowFacts>;
    fn minimized(&mut self, id: WindowId) -> bool;
    /// Current title ("" when gone).
    fn title(&mut self, id: WindowId) -> String;
    fn describe(&mut self, id: WindowId) -> WindowInfo;
    /// Windows whose activation must not move the active button: the bar itself and temporary
    /// system UI. Clicking the bar would otherwise turn "minimize" into "activate".
    fn keeps_foreground(&mut self, _id: WindowId) -> bool {
        false
    }
}

pub struct Tracker<S: WindowSource> {
    src: S,
    entries: HashMap<WindowId, Window>,
    foreground: WindowId,
    changed: bool,
}

impl<S: WindowSource> Tracker<S> {
    pub fn new(src: S) -> Self {
        Tracker { src, entries: HashMap::new(), foreground: 0, changed: false }
    }

    pub fn source(&mut self) -> &mut S {
        &mut self.src
    }

    pub fn foreground(&self) -> WindowId {
        self.foreground
    }

    /// Applies one event; true when the button list may have changed (a window came, went, was
    /// minimized, the active button moved). A new title alone changes no button.
    pub fn handle(&mut self, ev: WindowEvent, id: WindowId, now: Ms) -> bool {
        self.changed = false;
        match ev {
            WindowEvent::Hidden => self.remove(id),
            WindowEvent::Renamed => {
                if let Some(w) = self.entries.get_mut(&id) {
                    let title = self.src.title(id);
                    if !title.trim().is_empty() {
                        w.title = title;
                        return false;
                    }
                }
                // An unknown window may just have got the title that makes it eligible; a known one may have lost it.
                self.consider(id, now, false);
            }
            WindowEvent::Foreground => {
                if self.src.keeps_foreground(id) {
                    return false;
                }
                if self.foreground != id {
                    self.foreground = id;
                    self.changed = true; // the active button moves
                }
                if let Some(w) = self.entries.get_mut(&id) {
                    if w.flashing {
                        w.flashing = false;
                        self.changed = true;
                    }
                }
                self.consider(id, now, false);
            }
            WindowEvent::Shown | WindowEvent::StateChanged => self.consider(id, now, false),
        }
        self.changed
    }

    /// `HSHELL_FLASH` (on) or `HSHELL_REDRAW` (off) of a tracked window. A window in front never flashes.
    pub fn set_flashing(&mut self, id: WindowId, on: bool) -> bool {
        let on = on && id != self.foreground;
        match self.entries.get_mut(&id) {
            Some(w) if w.flashing != on => {
                w.flashing = on;
                true
            }
            _ => false,
        }
    }

    /// Re-reads from a full enumeration (start, Explorer restart). Known windows keep their
    /// first-seen time; gone ones are dropped. On the initial scan new windows are dated by their
    /// program's start time, because the enumeration order is a Z-order, not a launch order.
    pub fn resync(&mut self, ids: &[WindowId], initial: bool, now: Ms) -> bool {
        self.changed = false;
        let listed: HashSet<WindowId> = ids.iter().copied().collect();
        let gone: Vec<WindowId> = self.entries.keys().filter(|id| !listed.contains(id)).copied().collect();
        for id in gone {
            self.remove(id);
        }
        let (known, added): (Vec<WindowId>, Vec<WindowId>) = ids.iter().partition(|id| self.entries.contains_key(id));
        for id in known.into_iter().chain(added) {
            self.consider(id, now, initial);
        }
        self.changed
    }

    pub fn windows(&self) -> Vec<Window> {
        self.entries.values().cloned().collect()
    }

    /// Copy of `ws` with current titles (button lists rebuild only when windows come and go).
    pub fn fresh(&mut self, ws: &[Window]) -> Vec<Window> {
        ws.iter()
            .map(|w| {
                let mut w = w.clone();
                let title = self.src.title(w.id);
                if !title.trim().is_empty() {
                    if let Some(e) = self.entries.get_mut(&w.id) {
                        e.title = title.clone();
                    }
                    w.title = title;
                } else if let Some(e) = self.entries.get(&w.id) {
                    if !e.title.trim().is_empty() {
                        w.title = e.title.clone();
                    }
                }
                w
            })
            .collect()
    }

    /// Current buttons.
    pub fn groups(&self, pins: &[PinnedApp]) -> Vec<AppGroup> {
        group_apps(pins, &self.windows(), self.foreground)
    }

    fn remove(&mut self, id: WindowId) {
        if self.entries.remove(&id).is_some() {
            self.changed = true;
        }
    }

    /// Gives each concrete group its earliest known appearance (membership comes from `group_apps`).
    fn share_app_since(&mut self) {
        for g in group_apps(&[], &self.windows(), 0) {
            let since = group_since(&g);
            for w in &g.windows {
                if let Some(e) = self.entries.get_mut(&w.id) {
                    e.app_since = since;
                }
            }
        }
    }

    fn consider(&mut self, id: WindowId, now: Ms, initial: bool) {
        let Some(facts) = self.src.facts(id) else {
            self.remove(id);
            return;
        };
        if !is_taskbar_window(&facts) {
            self.remove(id);
            return;
        }
        if !self.entries.contains_key(&id) {
            let info = self.src.describe(id);
            let seen = if initial && info.launched != 0 && info.launched < now { info.launched } else { now };
            self.entries.insert(
                id,
                Window {
                    id,
                    identity: info.identity,
                    app_name: info.app_name,
                    is_echo: info.is_echo,
                    first_seen: seen,
                    app_since: seen,
                    title: facts.title.clone(),
                    ..Default::default()
                },
            );
            self.changed = true;
            self.share_app_since();
        }
        // A UWP frame or a just-started window may not know its program yet: ask again.
        if self.entries.get(&id).is_some_and(|w| w.identity.key().is_empty()) {
            let info = self.src.describe(id);
            if !info.identity.key().is_empty() {
                if let Some(w) = self.entries.get_mut(&id) {
                    w.identity = info.identity;
                    w.app_name = info.app_name;
                    w.is_echo = info.is_echo;
                    self.changed = true;
                }
            }
        }
        let minimized = self.src.minimized(id);
        if let Some(w) = self.entries.get_mut(&id) {
            if w.minimized != minimized {
                w.minimized = minimized;
                self.changed = true;
            }
            w.title = facts.title;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pins: Taskband order blob
// ---------------------------------------------------------------------------------------------

/// Inputs the pinned list is derived from; compared as a whole to know when to rebuild.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinSources {
    /// Shortcut file name → modification time (any unit).
    pub links: HashMap<String, u64>,
    pub order: Vec<u8>,
}

/// One entry recovered from the Explorer Taskband "Favorites" blob.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinRef {
    /// Lower-case base name of a `.lnk` file.
    pub link_name: String,
    pub aumid: String,
}

fn plausible(u: u16) -> bool {
    matches!(u, 0x20..=0x7e | 0xA0..=0x17F | 0x400..=0x4FF | 0x2010..=0x2027)
}

/// UTF-16LE strings of at least `min_len` plausible characters that end with 0x0000, found
/// anywhere in an opaque blob (any alignment).
fn utf16_strings(blob: &[u8], min_len: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    while start + 1 < blob.len() {
        let mut units: Vec<u16> = Vec::new();
        let mut i = start;
        while i + 1 < blob.len() {
            let u = u16::from(blob[i]) | u16::from(blob[i + 1]) << 8;
            if !plausible(u) {
                break;
            }
            units.push(u);
            i += 2;
        }
        if units.len() >= min_len && i + 1 < blob.len() && blob[i] == 0 && blob[i + 1] == 0 {
            out.push(String::from_utf16_lossy(&units));
            start = i + 1;
        }
        start += 1;
    }
    out
}

/// `Name_<13 chars>!App`, the shape of a packaged AUMID.
pub fn looks_like_package_aumid(s: &str) -> bool {
    let Some((fam, app)) = s.split_once('!') else { return false };
    let Some((name, hash)) = fam.rsplit_once('_') else { return false };
    let ok = |c: char, extra: &str| c.is_ascii_alphanumeric() || extra.contains(c);
    !name.is_empty()
        && name.chars().all(|c| ok(c, ".-"))
        && hash.len() == 13
        && hash.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !app.is_empty()
        && app.chars().all(|c| ok(c, ".-_"))
}

/// Heuristic parser; never fails, unrecognised data gives no refs.
pub fn parse_pinned_order(blob: &[u8]) -> Vec<PinRef> {
    let mut refs = Vec::new();
    let mut seen = HashSet::new();
    for s in utf16_strings(blob, 4) {
        let r = if s.to_lowercase().ends_with(".lnk") {
            PinRef { link_name: base_name(&s).to_lowercase(), aumid: String::new() }
        } else if looks_like_package_aumid(&s) {
            PinRef { link_name: String::new(), aumid: s }
        } else {
            continue;
        };
        if seen.insert((r.link_name.clone(), r.aumid.clone())) {
            refs.push(r);
        }
    }
    refs
}

/// Orders pins by refs (link name or AUMID), then the rest by name. AUMID refs without a
/// matching pin become new Store pins.
pub fn order_pins(pins: &[PinnedApp], refs: &[PinRef]) -> Vec<PinnedApp> {
    let mut used = vec![false; pins.len()];
    let mut out = Vec::with_capacity(pins.len() + refs.len());
    for r in refs {
        let hit = pins.iter().enumerate().find(|(i, p)| {
            !used[*i]
                && if !r.link_name.is_empty() {
                    base_name(&p.launch_target).eq_ignore_ascii_case(&r.link_name)
                } else {
                    !r.aumid.is_empty() && p.identity.aumid == r.aumid
                }
        });
        match hit {
            Some((i, p)) => {
                used[i] = true;
                out.push(p.clone());
            }
            None if r.link_name.is_empty() && !r.aumid.is_empty() => out.push(PinnedApp {
                identity: Identity { aumid: r.aumid.clone(), ..Default::default() },
                name: r.aumid.clone(),
                launch_target: format!("shell:AppsFolder\\{}", r.aumid),
            }),
            None => {}
        }
    }
    let mut rest: Vec<PinnedApp> = pins.iter().zip(&used).filter(|(_, u)| !**u).map(|(p, _)| p.clone()).collect();
    rest.sort_by_key(|p| p.name.to_lowercase());
    out.extend(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(exe: &str, aumid: &str) -> Identity {
        Identity { exe_path: exe.into(), aumid: aumid.into(), package_family: String::new() }
    }

    fn win(n: u64, ident: Identity, seen: Ms) -> Window {
        Window {
            id: n,
            identity: ident,
            title: format!("w{n}"),
            first_seen: seen,
            app_since: seen,
            ..Default::default()
        }
    }

    fn facts() -> WindowFacts {
        WindowFacts { visible: true, title: "T".into(), class: "App".into(), ..Default::default() }
    }

    // ---- taskbar window rule ----

    #[test]
    fn taskbar_window_table() {
        type Tweak = fn(&mut WindowFacts);
        let cases: Vec<(&str, Tweak, bool)> = vec![
            ("plain", |_| {}, true),
            ("invisible", |f| f.visible = false, false),
            ("cloaked (suspended UWP, other desktop)", |f| f.cloaked = true, false),
            ("no title", |f| f.title = "  ".into(), false),
            ("tool window", |f| f.tool_window = true, false),
            ("owned dialog", |f| f.owned = true, false),
            (
                "owned but appwindow",
                |f| {
                    f.owned = true;
                    f.app_window = true
                },
                true,
            ),
            (
                "tool but appwindow",
                |f| {
                    f.tool_window = true;
                    f.app_window = true
                },
                true,
            ),
            ("noactivate popup", |f| f.no_activate = true, false),
            ("taskbar itself", |f| f.class = "Shell_TrayWnd".into(), false),
            ("second taskbar", |f| f.class = "Shell_SecondaryTrayWnd".into(), false),
            ("desktop", |f| f.class = "Progman".into(), false),
            ("workerw", |f| f.class = "WorkerW".into(), false),
            ("bare corewindow", |f| f.class = "Windows.UI.Core.CoreWindow".into(), false),
            ("uwp frame", |f| f.class = "ApplicationFrameWindow".into(), true),
            (
                "ignored class beats appwindow",
                |f| {
                    f.class = "Progman".into();
                    f.app_window = true
                },
                false,
            ),
        ];
        for (name, tweak, want) in cases {
            let mut f = facts();
            tweak(&mut f);
            assert_eq!(is_taskbar_window(&f), want, "{name}");
        }
    }

    // ---- identity ----

    #[test]
    fn key_precedence() {
        let t = [
            (id(r"C:\A\x.exe", "App.Id"), "aumid:app.id"),
            (
                Identity { package_family: "Pkg_abc".into(), exe_path: r"C:\A\x.exe".into(), ..Default::default() },
                "pkg:pkg_abc",
            ),
            (id(r"C:/Apps/Tool.EXE ", ""), r"exe:c:\apps\tool.exe"),
            (id(r"C:\Windows\System32\ApplicationFrameHost.exe", ""), ""),
            (Identity::default(), ""),
        ];
        for (i, want) in t {
            assert_eq!(i.key(), want, "{i:?}");
        }
    }

    #[test]
    fn family_from_packaged_aumid() {
        let i = id("", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify");
        assert_eq!(i.family(), "spotifyab.spotifymusic_zpdnekdrzrea0");
        assert_eq!(id("", "Chrome.UserData.Profile 1").family(), "");
    }

    #[test]
    fn same_app_table() {
        let chrome = r"C:\Chrome\chrome.exe";
        let host = r"C:\W\ApplicationFrameHost.exe";
        let t = [
            ("chrome profiles stay apart", id(chrome, "Chrome.P1"), id(chrome, "Chrome.P2"), false),
            ("same aumid any case", id(chrome, "Chrome.P1"), id("", "chrome.p1"), true),
            ("lnk without aumid joins window with aumid", id(chrome, ""), id(chrome, "Chrome.P1"), true),
            (
                "store apps sharing host exe stay apart",
                id(r"C:\H\host.exe", "A_aaaaaaaaaaaaa!X"),
                id(r"C:\H\host.exe", "B_bbbbbbbbbbbbb!X"),
                false,
            ),
            ("different exes", id(r"C:\a.exe", ""), id(r"C:\b.exe", ""), false),
            ("frame host never joins by exe", id(host, ""), id(host, ""), false),
            ("unknown never joins", Identity::default(), Identity::default(), false),
            ("exe path normalised", id(r"C:/Apps/Tool.exe", ""), id(r"c:\apps\tool.EXE", ""), true),
            (
                "family joins pin family with window family",
                Identity { package_family: "P_abc".into(), ..Default::default() },
                id("", "P_abc!App"),
                true,
            ),
        ];
        for (name, a, b, want) in t {
            assert_eq!(same_app(&a, &b), want, "{name}");
            assert_eq!(same_app(&b, &a), want, "{name} (symmetric)");
        }
    }

    // ---- grouping ----

    #[test]
    fn chrome_profiles_are_separate_buttons_in_open_order() {
        let c = r"C:\Chrome\chrome.exe";
        let ws = [win(1, id(c, "Chrome.P1"), 10), win(2, id(c, "Chrome.P2"), 20), win(3, id(c, "Chrome.P1"), 30)];
        let g = group_apps(&[], &ws, 0);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].windows.iter().map(|w| w.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(g[1].windows.len(), 1);
        assert_eq!(g[0].name, "chrome");
    }

    #[test]
    fn uwp_frame_resolves_to_real_app_not_frame_host() {
        // The platform resolved the CoreWindow's process: real exe + package AUMID.
        let calc =
            id(r"C:\Program Files\WindowsApps\Calc\Calculator.exe", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        let settings = id(
            r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe",
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
        );
        // An unresolved frame (elevated app behind the host) has only the host exe.
        let host1 = id(r"C:\Windows\System32\ApplicationFrameHost.exe", "");
        let host2 = id(r"C:\Windows\System32\ApplicationFrameHost.exe", "");
        let ws = [win(1, calc, 1), win(2, settings, 2), win(3, host1, 3), win(4, host2, 4)];
        let g = group_apps(&[], &ws, 0);
        assert_eq!(g.len(), 4, "unresolved frames must not merge into one button");
        assert_eq!(g[0].name, "Calculator");
        assert!(g[2].key.starts_with("hwnd:") && g[3].key.starts_with("hwnd:"));
        assert_eq!(g[2].name, "w3", "title is the name of a host-only window");
    }

    #[test]
    fn steam_game_does_not_join_steam() {
        let steam = id(r"C:\Steam\steam.exe", "");
        let game = id(r"D:\Games\Hades\Hades.exe", "");
        let ws = [win(1, steam.clone(), 1), win(2, game, 2), win(3, steam, 3)];
        let g = group_apps(&[], &ws, 0);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].windows.len(), 2);
        assert_eq!(g[1].name, "Hades");
    }

    #[test]
    fn explorer_windows_share_one_button() {
        let e = id(r"C:\Windows\explorer.exe", "Microsoft.Windows.Explorer");
        let g = group_apps(&[], &[win(1, e.clone(), 1), win(2, e, 2)], 2);
        assert_eq!(g.len(), 1);
        assert!(g[0].active);
        assert_eq!(g[0].windows.len(), 2);
    }

    #[test]
    fn elevated_window_without_identity_gets_own_button() {
        let ws = [win(7, Identity::default(), 1), win(8, Identity::default(), 2)];
        let g = group_apps(&[], &ws, 8);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].key, "hwnd:7");
        assert!(g[1].active && !g[0].active);
        assert_eq!(g[0].name, "w7");
    }

    #[test]
    fn pins_first_in_given_order_and_merge_with_running() {
        let pins = [
            PinnedApp { identity: id(r"C:\b.exe", ""), name: "B".into(), launch_target: "b.lnk".into() },
            PinnedApp { identity: id(r"C:\a.exe", ""), name: "A".into(), launch_target: "a.lnk".into() },
            PinnedApp { identity: id(r"C:\B.EXE", ""), name: "dup".into(), launch_target: "dup.lnk".into() },
        ];
        let ws = [win(1, id(r"C:\z.exe", ""), 1), win(2, id(r"C:\a.exe", "A.Id"), 2)];
        let g = group_apps(&pins, &ws, 2);
        let names: Vec<_> = g.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["B", "A", "z"]);
        assert!(g[0].pinned && !g[0].running);
        assert!(g[1].pinned && g[1].running && g[1].active);
        assert!(!g[2].pinned && g[2].running);
    }

    #[test]
    fn store_pin_matches_window_aumid_case_insensitively() {
        let pin = PinnedApp {
            identity: id("", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            name: "Spotify".into(),
            launch_target: r"shell:AppsFolder\X".into(),
        };
        let w = win(9, id(r"C:\WindowsApps\Spotify.exe", "spotifyab.spotifymusic_zpdnekdrzrea0!spotify"), 1);
        let g = group_apps(&[pin], &[w], 9);
        assert_eq!(g.len(), 1);
        assert!(g[0].pinned && g[0].running && g[0].active);
    }

    #[test]
    fn echo_windows_are_not_buttons() {
        let mut w = win(1, id(r"C:\echo.exe", ""), 1);
        w.is_echo = true;
        assert!(group_apps(&[], &[w], 1).is_empty());
    }

    #[test]
    fn program_keeps_its_place_when_oldest_window_closes() {
        // App X appeared at 10, app Y at 20; X's first window closed, the second opened at 30.
        let mut x2 = win(3, id(r"C:\x.exe", ""), 30);
        x2.app_since = 10;
        let g = group_apps(&[], &[win(2, id(r"C:\y.exe", ""), 20), x2], 0);
        assert_eq!(g[0].name, "x");
    }

    #[test]
    fn attention_only_when_not_in_front() {
        let mut w = win(1, id(r"C:\a.exe", ""), 1);
        w.flashing = true;
        assert!(group_apps(&[], &[w.clone()], 0)[0].attention);
        assert!(!group_apps(&[], &[w], 1)[0].attention);
    }

    #[test]
    fn which_button_does_window_belong_to() {
        let c = r"C:\c.exe";
        let ws = [win(1, id(c, "P1"), 1), win(2, id(c, "P2"), 2)];
        let g = group_apps(&[], &ws, 0);
        assert_eq!(button_of_window(&g, 2), Some(1));
        assert_eq!(button_of_window(&g, 99), None);
        assert_eq!(button_for_identity(&g, &id(c, "p1")), Some(0));
        assert_eq!(button_for_identity(&g, &id(r"C:\other.exe", "")), None);
    }

    // ---- clicks ----

    fn group_of(ws: Vec<Window>) -> AppGroup {
        AppGroup { windows: ws, ..Default::default() }
    }

    #[test]
    fn left_click_table() {
        let w = |n, min| Window { id: n, minimized: min, ..Default::default() };
        assert_eq!(choose_click(&group_of(vec![]), 0), ClickAction::Launch);
        assert_eq!(choose_click(&group_of(vec![w(1, false)]), 1), ClickAction::Minimize(1));
        assert_eq!(choose_click(&group_of(vec![w(1, true)]), 1), ClickAction::Activate(1));
        assert_eq!(choose_click(&group_of(vec![w(1, false)]), 2), ClickAction::Activate(1));
        assert_eq!(choose_click(&group_of(vec![w(1, false), w(2, false)]), 1), ClickAction::Menu);
    }

    #[test]
    fn middle_click_table() {
        let w = |n, seen| Window { id: n, first_seen: seen, ..Default::default() };
        let g = group_of(vec![w(1, 5), w(2, 9)]);
        assert_eq!(choose_middle_click(&g, MiddleClick::NewWindow, 1), ClickAction::Launch);
        assert_eq!(choose_middle_click(&g, MiddleClick::CloseWindow, 1), ClickAction::Close(1));
        assert_eq!(choose_middle_click(&g, MiddleClick::CloseWindow, 77), ClickAction::Close(2));
        assert_eq!(choose_middle_click(&group_of(vec![]), MiddleClick::CloseWindow, 0), ClickAction::Launch);
        assert_eq!(MiddleClick::parse("close"), MiddleClick::CloseWindow);
        assert_eq!(MiddleClick::parse("whatever"), MiddleClick::NewWindow);
        assert_eq!(MiddleClick::parse(MiddleClick::CloseWindow.as_str()), MiddleClick::CloseWindow);
    }

    // ---- tracker ----

    #[derive(Default)]
    struct Fake {
        wins: HashMap<WindowId, FakeWin>,
    }
    #[derive(Clone, Default)]
    struct FakeWin {
        title: String,
        visible: bool,
        child: bool,
        minimized: bool,
        exe: String,
        launched: Ms,
        own: bool,
    }
    impl WindowSource for Fake {
        fn keeps_foreground(&mut self, id: WindowId) -> bool {
            self.wins.get(&id).is_some_and(|w| w.own)
        }
        fn facts(&mut self, id: WindowId) -> Option<WindowFacts> {
            let Some(w) = self.wins.get(&id) else { return Some(WindowFacts::default()) };
            if w.child {
                return None;
            }
            Some(WindowFacts { visible: w.visible, title: w.title.clone(), class: "App".into(), ..Default::default() })
        }
        fn minimized(&mut self, id: WindowId) -> bool {
            self.wins.get(&id).is_some_and(|w| w.minimized)
        }
        fn title(&mut self, id: WindowId) -> String {
            self.wins.get(&id).map(|w| w.title.clone()).unwrap_or_default()
        }
        fn describe(&mut self, id: WindowId) -> WindowInfo {
            let w = &self.wins[&id];
            WindowInfo { identity: id_of(&w.exe), launched: w.launched, ..Default::default() }
        }
    }
    fn id_of(exe: &str) -> Identity {
        id(exe, "")
    }
    fn fw(title: &str, exe: &str) -> FakeWin {
        FakeWin { title: title.into(), visible: true, exe: exe.into(), ..Default::default() }
    }

    #[test]
    fn tracker_adds_hides_and_ignores_children() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("a", r"C:\a.exe"));
        t.source().wins.insert(2, FakeWin { child: true, ..fw("c", r"C:\c.exe") });
        assert!(t.handle(WindowEvent::Shown, 1, 100));
        assert!(!t.handle(WindowEvent::Shown, 2, 101));
        assert_eq!(t.windows().len(), 1);
        assert!(!t.handle(WindowEvent::Shown, 1, 102), "nothing changed");
        assert!(t.handle(WindowEvent::Hidden, 1, 103));
        assert!(t.windows().is_empty());
    }

    #[test]
    fn tracker_window_that_gets_title_later_appears() {
        for ev in [WindowEvent::Renamed, WindowEvent::Foreground] {
            let mut t = Tracker::new(Fake::default());
            t.source().wins.insert(1, fw("", r"C:\a.exe"));
            t.handle(WindowEvent::Shown, 1, 1);
            assert!(t.windows().is_empty());
            t.source().wins.get_mut(&1).unwrap().title = "Doc".into();
            assert!(t.handle(ev, 1, 2));
            assert_eq!(t.windows().len(), 1);
        }
    }

    #[test]
    fn tracker_rename_of_known_window_is_not_a_list_change() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("a", r"C:\a.exe"));
        t.handle(WindowEvent::Shown, 1, 1);
        t.source().wins.get_mut(&1).unwrap().title = "b".into();
        assert!(!t.handle(WindowEvent::Renamed, 1, 2));
        assert_eq!(t.windows()[0].title, "b");
    }

    #[test]
    fn tracker_minimize_state_is_a_change() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("a", r"C:\a.exe"));
        t.handle(WindowEvent::Shown, 1, 1);
        t.source().wins.get_mut(&1).unwrap().minimized = true;
        assert!(t.handle(WindowEvent::StateChanged, 1, 2));
        assert!(t.windows()[0].minimized);
    }

    #[test]
    fn tracker_flash_until_foreground() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("a", r"C:\a.exe"));
        t.source().wins.insert(2, fw("b", r"C:\b.exe"));
        t.handle(WindowEvent::Shown, 1, 1);
        t.handle(WindowEvent::Shown, 2, 2);
        t.handle(WindowEvent::Foreground, 2, 3);
        assert!(!t.set_flashing(2, true), "the foreground window never flashes");
        assert!(t.set_flashing(1, true));
        assert!(!t.set_flashing(1, true), "no change");
        assert!(t.groups(&[])[0].attention);
        t.handle(WindowEvent::Foreground, 1, 4);
        assert!(!t.windows().iter().any(|w| w.flashing));
        assert!(!t.set_flashing(99, true));
    }

    #[test]
    fn tracker_resync_keeps_first_seen_and_drops_gone() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("a", r"C:\a.exe"));
        t.source().wins.insert(2, fw("b", r"C:\b.exe"));
        t.resync(&[1, 2], false, 100);
        t.source().wins.remove(&2);
        t.source().wins.insert(3, fw("c", r"C:\c.exe"));
        assert!(t.resync(&[1, 3], false, 200));
        let mut ws = t.windows();
        ws.sort_by_key(|w| w.id);
        assert_eq!((ws[0].id, ws[0].first_seen), (1, 100));
        assert_eq!((ws[1].id, ws[1].first_seen), (3, 200));
    }

    #[test]
    fn tracker_initial_scan_orders_by_program_launch_not_z_order() {
        let mut t = Tracker::new(Fake::default());
        // Z-order lists c first, but a was launched first.
        for (id, exe, l) in [(3, r"C:\c.exe", 300), (2, r"C:\b.exe", 200), (1, r"C:\a.exe", 100)] {
            t.source().wins.insert(id, FakeWin { launched: l, ..fw(exe, exe) });
        }
        t.resync(&[3, 2, 1], true, 1000);
        let names: Vec<_> = t.groups(&[]).iter().map(|g| g.name.clone()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        // Afterwards a resync must not backdate new windows.
        t.source().wins.insert(4, FakeWin { launched: 50, ..fw("d", r"C:\d.exe") });
        t.resync(&[1, 2, 3, 4], false, 2000);
        assert_eq!(t.groups(&[]).last().unwrap().name, "d");
    }

    #[test]
    fn tracker_oldest_window_found_later_dates_whole_group() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, FakeWin { launched: 500, ..fw("new", r"C:\x.exe") });
        t.source().wins.insert(2, FakeWin { launched: 100, ..fw("old", r"C:\x.exe") });
        t.source().wins.insert(3, FakeWin { launched: 300, ..fw("y", r"C:\y.exe") });
        t.resync(&[1, 3, 2], true, 1000);
        let names: Vec<_> = t.groups(&[]).iter().map(|g| g.name.clone()).collect();
        assert_eq!(names, ["x", "y"]);
    }

    #[test]
    fn tracker_focusing_the_bar_keeps_the_active_button() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("a", r"C:\a.exe"));
        t.source().wins.insert(9, FakeWin { own: true, ..fw("bar", r"C:\echo.exe") });
        t.resync(&[1], false, 1);
        t.handle(WindowEvent::Foreground, 1, 2);
        assert!(!t.handle(WindowEvent::Foreground, 9, 3));
        assert_eq!(t.foreground(), 1);
        assert_eq!(choose_click(&t.groups(&[])[0], t.foreground()), ClickAction::Minimize(1));
    }

    #[test]
    fn tracker_asks_again_while_the_program_is_unknown() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("uwp", ""));
        t.handle(WindowEvent::Shown, 1, 1);
        assert_eq!(t.groups(&[])[0].key, "hwnd:1");
        t.source().wins.get_mut(&1).unwrap().exe = r"C:\calc.exe".into();
        assert!(t.handle(WindowEvent::StateChanged, 1, 2));
        assert_eq!(t.groups(&[])[0].key, r"exe:c:\calc.exe");
    }

    #[test]
    fn tracker_fresh_titles() {
        let mut t = Tracker::new(Fake::default());
        t.source().wins.insert(1, fw("old", r"C:\a.exe"));
        t.handle(WindowEvent::Shown, 1, 1);
        let ws = t.windows();
        t.source().wins.get_mut(&1).unwrap().title = "new".into();
        assert_eq!(t.fresh(&ws)[0].title, "new");
        t.source().wins.get_mut(&1).unwrap().title = String::new();
        assert_eq!(t.fresh(&ws)[0].title, "new", "falls back to the last known title");
    }

    // ---- pins ----

    fn utf16z(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn parses_pinned_order_blob() {
        let mut blob = vec![1, 2, 3, 0xff];
        blob.extend(utf16z("Google Chrome.lnk"));
        blob.extend([9, 9, 9]);
        blob.extend(utf16z("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        blob.extend(utf16z("Google Chrome.lnk"));
        blob.extend(utf16z("ab"));
        let refs = parse_pinned_order(&blob);
        assert_eq!(refs.len(), 2, "{refs:?}");
        assert_eq!(refs[0].link_name, "google chrome.lnk");
        assert_eq!(refs[1].aumid, "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify");
        assert!(parse_pinned_order(&[0xff, 0xfe, 1, 2, 3]).is_empty());
    }

    #[test]
    fn orders_pins_by_refs_then_name_and_adds_store_pins() {
        let pin =
            |n: &str, t: &str, a: &str| PinnedApp { identity: id("", a), name: n.into(), launch_target: t.into() };
        let pins =
            [pin("Zed", r"C:\P\Zed.lnk", ""), pin("Alpha", r"C:\P\Alpha.lnk", ""), pin("Mid", r"C:\P\Mid.lnk", "")];
        let refs = [
            PinRef { link_name: "mid.lnk".into(), ..Default::default() },
            PinRef { aumid: "N_abcdefghijklm!App".into(), ..Default::default() },
            PinRef { link_name: "gone.lnk".into(), ..Default::default() },
        ];
        let out = order_pins(&pins, &refs);
        let names: Vec<_> = out.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Mid", "N_abcdefghijklm!App", "Alpha", "Zed"]);
        assert_eq!(out[1].launch_target, r"shell:AppsFolder\N_abcdefghijklm!App");
    }

    #[test]
    fn pin_sources_differ_by_order_alone() {
        let a = PinSources { links: HashMap::from([("a.lnk".into(), 1)]), order: vec![1] };
        let mut b = a.clone();
        assert_eq!(a, b);
        b.order = vec![2];
        assert_ne!(a, b);
    }
}
