//! Pure tray state machine: icon list updates, version tracking, GUID/HWND keying,
//! tooltip display name fallback, anchor lifetime, and event subscriber bus.

use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use echo_core::screen_side::Rect;

use crate::icons::IconBitmap;

use super::clicks::{hex16, IconId};
use super::protocol::{NotifyOp, ParsedNotify, NIF_ICON, NIF_MESSAGE, NIF_STATE, NIF_TIP};

pub const ANCHOR_LIFETIME: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIcon {
    pub id: String,
    pub name: String,
    pub icon: Option<Arc<IconBitmap>>,
    pub tooltip: String,
    pub exe_path: String,
    pub pid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    IconsChanged(Vec<TrayIcon>),
}

/// How we know of an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The program added it here.
    Added,
    /// The program changed it, the beginning went past us.
    Partial,
    /// Explorer has it. The program need not have told us its callback.
    Explorer,
}

/// An icon that Explorer has and the program did not send. Callback 0: not known.
#[derive(Clone, Debug)]
pub struct Recovered {
    pub hwnd: isize,
    pub uid: u32,
    pub guid: Option<[u8; 16]>,
    pub tip: String,
    /// Stands in when Windows recorded no picture.
    pub icon: Option<Arc<IconBitmap>>,
    pub callback: u32,
    pub version: u32,
}

#[derive(Clone, Debug)]
pub struct TrayEntry {
    pub key: String,
    pub origin: Origin,
    pub hwnd: isize,
    pub uid: u32,
    pub guid: Option<[u8; 16]>,
    pub callback: u32,
    pub version: u32,
    pub raw_hicon: isize,
    pub icon: Option<Arc<IconBitmap>>,
    pub tip: String,
    pub hidden: bool,
    pub pid: u32,
    pub exe: String,
    pub description: String,
}

impl TrayEntry {
    pub fn id(&self) -> IconId {
        self.guid.map_or(IconId::Uid(self.uid), IconId::Guid)
    }

    fn clickable(&self) -> bool {
        self.callback != 0 || self.origin == Origin::Explorer
    }
}

/// Platform boundary so `TrayState` stays pure and testable without Win32 handles.
pub trait TrayPlatform {
    fn process_info(&self, hwnd: isize) -> (u32, String);
    fn file_description(&self, exe: &str) -> String;
    fn copy_icon(&mut self, key: &str, raw_hicon: isize) -> Option<Arc<IconBitmap>>;
    fn drop_icon(&mut self, key: &str);
    fn snapshot_icon(&self, exe: &str) -> Option<Arc<IconBitmap>>;
    fn is_window(&self, hwnd: isize) -> bool;
}

pub fn format_key(hwnd: isize, uid: u32, guid: Option<[u8; 16]>) -> String {
    if let Some(g) = guid {
        format!("g{}", hex16(&g))
    } else {
        format!("h{:x}:{uid}", hwnd as usize)
    }
}

fn exe_stem(path: &str) -> &str {
    let base = path.rsplit(['\\', '/']).next().unwrap_or(path);
    if base.len() > 4 && base.is_char_boundary(base.len() - 4) && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
        &base[..base.len() - 4]
    } else {
        base
    }
}

/// The picture of a listed icon (`None`: could not be read, the name's first letter stands in),
/// or why the icon is not listed.
fn picture(entry: &TrayEntry, platform: &impl TrayPlatform) -> Result<Option<Arc<IconBitmap>>, &'static str> {
    if !entry.clickable() {
        return Err("it cannot be clicked");
    }
    if entry.raw_hicon == 0 {
        if entry.origin == Origin::Explorer {
            let picture = platform.snapshot_icon(&entry.exe).or_else(|| entry.icon.clone());
            return if entry.hidden { Err("the program hides it") } else { Ok(picture) };
        }
        // Programs may leave out the picture (and send the icon hidden) when the tray restarts.
        // Windows still keeps the picture, and the hidden flag is not the program's decision then.
        return platform.snapshot_icon(&entry.exe).map(Some).ok_or("it has no picture");
    }
    if entry.hidden {
        return Err("the program hides it");
    }
    Ok(entry.icon.clone().or_else(|| platform.snapshot_icon(&entry.exe)))
}

#[derive(Default)]
pub struct TrayState {
    entries: HashMap<String, TrayEntry>,
    deletes: u64,
}

impl TrayState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entry(&self, id: &str) -> Option<&TrayEntry> {
        self.entries.get(id)
    }

    /// Applies one parsed `Shell_NotifyIcon` message; returns `true` when visible list state changed.
    pub fn apply(&mut self, msg: &ParsedNotify, platform: &mut impl TrayPlatform) -> bool {
        let key = format_key(msg.hwnd, msg.uid, msg.guid);
        match msg.op {
            NotifyOp::Delete => {
                self.deletes += 1;
                if let Some(removed) = self.entries.remove(&key) {
                    platform.drop_icon(&key);
                    crate::debug!("tray: {} deleted its icon ({key})", removed.exe);
                    true
                } else {
                    false
                }
            }
            NotifyOp::SetFocus => false,
            NotifyOp::Add | NotifyOp::Modify | NotifyOp::SetVersion => {
                let mut changed = msg.op == NotifyOp::Add && self.replace_recovered(&key, msg, platform);
                if !self.entries.contains_key(&key) {
                    if msg.op == NotifyOp::SetVersion || msg.hwnd == 0 {
                        return false;
                    }
                    let (pid, exe) = platform.process_info(msg.hwnd);
                    self.entries.insert(
                        key.clone(),
                        TrayEntry {
                            key: key.clone(),
                            origin: if msg.op == NotifyOp::Add { Origin::Added } else { Origin::Partial },
                            hwnd: msg.hwnd,
                            uid: msg.uid,
                            guid: msg.guid,
                            callback: 0,
                            version: 0,
                            raw_hicon: 0,
                            icon: None,
                            tip: String::new(),
                            hidden: false,
                            pid,
                            exe,
                            description: String::new(),
                        },
                    );
                    changed = true;
                }
                let Some(entry) = self.entries.get_mut(&key) else {
                    return false;
                };
                if msg.hwnd != 0 {
                    entry.hwnd = msg.hwnd;
                }
                match msg.op {
                    NotifyOp::SetVersion => {
                        entry.version = msg.version;
                        return false;
                    }
                    NotifyOp::Add => {
                        entry.origin = Origin::Added;
                        entry.version = 0;
                    }
                    _ => {}
                }
                if msg.flags & NIF_MESSAGE != 0 && entry.callback != msg.callback {
                    entry.callback = msg.callback;
                    changed = true;
                }
                // An unread picture gets another chance when the program sends it again.
                let unread = entry.raw_hicon != 0 && entry.icon.is_none();
                if msg.flags & NIF_ICON != 0 && (entry.raw_hicon != msg.hicon || unread) {
                    entry.raw_hicon = msg.hicon;
                    if msg.hicon == 0 {
                        platform.drop_icon(&key);
                        entry.icon = None;
                    } else {
                        entry.icon = platform.copy_icon(&key, msg.hicon);
                    }
                    changed = true;
                }
                if msg.flags & NIF_TIP != 0 {
                    if let Some(tip) = &msg.tip {
                        if tip != &entry.tip {
                            entry.tip = tip.clone();
                            changed = true;
                        }
                    }
                }
                if msg.flags & NIF_STATE != 0 {
                    if let Some(hidden) = msg.hidden {
                        if hidden != entry.hidden {
                            crate::debug!("tray: {} hidden={hidden} ({key})", entry.exe);
                            entry.hidden = hidden;
                            changed = true;
                        }
                    }
                }
                changed
            }
        }
    }

    /// The program adds its icon itself: what Explorer told of the same one goes, under another
    /// window too.
    fn replace_recovered(&mut self, key: &str, msg: &ParsedNotify, platform: &mut impl TrayPlatform) -> bool {
        if !self.entries.values().any(|e| e.origin == Origin::Explorer) {
            return false;
        }
        let (pid, _) = platform.process_info(msg.hwnd);
        let id = msg.guid.map_or(IconId::Uid(msg.uid), IconId::Guid);
        let same = |e: &TrayEntry| e.key == key || (e.pid == pid && e.id() == id) || !platform.is_window(e.hwnd);
        let old: Vec<String> =
            self.entries.values().filter(|e| e.origin == Origin::Explorer && same(e)).map(|e| e.key.clone()).collect();
        for k in &old {
            self.remove_one(k, platform);
        }
        !old.is_empty()
    }

    /// Lists an icon that only Explorer has. False when the program itself sent it.
    pub fn recover(&mut self, found: Recovered, platform: &impl TrayPlatform) -> bool {
        let key = format_key(found.hwnd, found.uid, found.guid);
        let half = self.entries.get(&key);
        if found.hwnd == 0 || half.is_some_and(|e| e.origin != Origin::Partial || e.callback != 0) {
            return false;
        }
        let (pid, exe) = platform.process_info(found.hwnd);
        let mut entry = TrayEntry {
            key: key.clone(),
            origin: Origin::Explorer,
            hwnd: found.hwnd,
            uid: found.uid,
            guid: found.guid,
            callback: found.callback,
            version: found.version,
            raw_hicon: 0,
            icon: found.icon,
            tip: found.tip,
            hidden: false,
            pid,
            exe,
            description: String::new(),
        };
        // What the program changed since is newer than the record.
        if let Some(half) = half {
            if !half.tip.is_empty() {
                entry.tip.clone_from(&half.tip);
            }
            if half.raw_hicon != 0 {
                entry.raw_hicon = half.raw_hicon;
                entry.icon.clone_from(&half.icon);
            }
            if found.guid.is_some() {
                entry.hwnd = half.hwnd;
            }
            entry.hidden = half.hidden;
        }
        self.entries.insert(key, entry);
        true
    }

    /// Grows with every icon that is deleted, known here or not.
    pub fn deletes(&self) -> u64 {
        self.deletes
    }

    /// Icons as the programs themselves added them.
    pub fn added(&self) -> impl Iterator<Item = &TrayEntry> {
        self.entries.values().filter(|e| e.origin == Origin::Added)
    }

    /// The window of an icon that Explorer told of is gone; the icon may be at another one.
    pub fn lost_recovered(&self, platform: &impl TrayPlatform) -> bool {
        self.entries.values().any(|e| e.origin == Origin::Explorer && !platform.is_window(e.hwnd))
    }

    /// Removes entries whose owner window is gone; returns `true` if any were removed.
    pub fn drop_dead(&mut self, platform: &mut impl TrayPlatform) -> bool {
        let dead: Vec<String> =
            self.entries.iter().filter(|(_, e)| !platform.is_window(e.hwnd)).map(|(k, _)| k.clone()).collect();
        if dead.is_empty() {
            return false;
        }
        for k in dead {
            if let Some(e) = self.entries.remove(&k) {
                platform.drop_icon(&k);
                crate::debug!("tray: window of {} is gone ({k})", e.exe);
            }
        }
        true
    }

    pub fn remove_one(&mut self, key: &str, platform: &mut impl TrayPlatform) -> bool {
        if self.entries.remove(key).is_some() {
            platform.drop_icon(key);
            true
        } else {
            false
        }
    }

    /// Whether there is an icon of the program that can be clicked, shown or not.
    pub fn has_icon_of(&self, exe: &str) -> bool {
        self.entries.values().any(|e| e.clickable() && e.exe.eq_ignore_ascii_case(exe))
    }

    /// Icons that are not listed: `(key, exe, why)`.
    pub fn skipped(&self, platform: &impl TrayPlatform) -> Vec<(String, String, &'static str)> {
        self.entries
            .values()
            .filter_map(|e| Some((e.key.clone(), e.exe.clone(), picture(e, platform).err()?)))
            .collect()
    }

    /// Returns visible icons sorted case-insensitively by name, tie-breaking by id.
    pub fn icons(&mut self, platform: &impl TrayPlatform) -> Vec<TrayIcon> {
        let mut out = Vec::with_capacity(self.entries.len());
        for entry in self.entries.values_mut() {
            let Ok(image) = picture(entry, platform) else { continue };
            if entry.description.is_empty() && !entry.exe.is_empty() {
                entry.description = platform.file_description(&entry.exe);
                if entry.description.is_empty() {
                    entry.description = exe_stem(&entry.exe).to_string();
                }
            }
            let first_line = entry.tip.split('\n').next().unwrap_or("").trim();
            let name = if !first_line.is_empty() {
                first_line.to_string()
            } else if !entry.description.is_empty() {
                entry.description.clone()
            } else {
                "Program".to_string()
            };
            out.push(TrayIcon {
                id: entry.key.clone(),
                name,
                icon: image,
                tooltip: entry.tip.clone(),
                exe_path: entry.exe.clone(),
                pid: entry.pid,
            });
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        out
    }
}

#[derive(Default)]
pub struct AnchorState {
    anchor: Option<(Rect, Instant)>,
}

impl AnchorState {
    pub fn set(&mut self, rect: Rect, now: Instant) {
        self.anchor = Some((rect, now));
    }

    pub fn current(&self, now: Instant, fallback: Option<Rect>) -> Option<Rect> {
        if let Some((rect, at)) = self.anchor {
            if now.saturating_duration_since(at) < ANCHOR_LIFETIME {
                return Some(rect);
            }
        }
        fallback
    }
}

#[derive(Default)]
pub struct TrayBus {
    subscribers: Vec<mpsc::Sender<TrayEvent>>,
}

impl TrayBus {
    pub fn subscribe(&mut self) -> mpsc::Receiver<TrayEvent> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.push(tx);
        rx
    }

    pub fn emit(&mut self, icons: Vec<TrayIcon>) {
        let ev = TrayEvent::IconsChanged(icons);
        self.subscribers.retain(|tx| tx.send(ev.clone()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::super::protocol::test_util::{blob_32, blob_64, BlobSpec};
    use super::super::protocol::*;
    use super::*;

    struct FakePlatform {
        exes: HashMap<isize, (u32, String)>,
        descriptions: HashMap<String, String>,
        snapshots: HashMap<String, Arc<IconBitmap>>,
        alive: HashMap<isize, bool>,
        live_icons: HashMap<String, isize>,
        dropped: Vec<String>,
        unreadable: bool,
    }

    impl FakePlatform {
        fn new() -> Self {
            Self {
                exes: HashMap::new(),
                descriptions: HashMap::new(),
                snapshots: HashMap::new(),
                alive: HashMap::new(),
                live_icons: HashMap::new(),
                dropped: Vec::new(),
                unreadable: false,
            }
        }

        fn dummy_bmp() -> Arc<IconBitmap> {
            Arc::new(IconBitmap { width: 1, height: 1, bgra: vec![0, 0, 0, 255] })
        }
    }

    impl TrayPlatform for FakePlatform {
        fn process_info(&self, hwnd: isize) -> (u32, String) {
            self.exes.get(&hwnd).cloned().unwrap_or((100, String::new()))
        }

        fn file_description(&self, exe: &str) -> String {
            self.descriptions.get(exe).cloned().unwrap_or_default()
        }

        fn copy_icon(&mut self, key: &str, raw_hicon: isize) -> Option<Arc<IconBitmap>> {
            if raw_hicon == 0 {
                return None;
            }
            self.live_icons.insert(key.to_string(), raw_hicon);
            (!self.unreadable).then(Self::dummy_bmp)
        }

        fn drop_icon(&mut self, key: &str) {
            self.live_icons.remove(key);
            self.dropped.push(key.to_string());
        }

        fn snapshot_icon(&self, exe: &str) -> Option<Arc<IconBitmap>> {
            self.snapshots.get(exe).cloned()
        }

        fn is_window(&self, hwnd: isize) -> bool {
            *self.alive.get(&hwnd).unwrap_or(&true)
        }
    }

    #[test]
    fn tray_notify_lifecycle() {
        let mut st = TrayState::new();
        let mut plat = FakePlatform::new();
        const HWND: u64 = 0x1234;

        let add = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: 0x8001,
            hicon: 0x55,
            tip: "Steam\nonline",
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&add, &mut plat));
        let icons = st.icons(&plat);
        assert_eq!(icons.len(), 1);
        assert_eq!(icons[0].name, "Steam");
        assert_eq!(icons[0].tooltip, "Steam\nonline");
        assert!(plat.live_icons.contains_key("h1234:7"));

        let mod_tip = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            flags: NIF_TIP,
            tip: "Steam 2",
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&mod_tip, &mut plat));
        let icons = st.icons(&plat);
        assert_eq!(icons.len(), 1);
        assert_eq!(icons[0].name, "Steam 2");

        let hide = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            flags: NIF_STATE,
            state: NIS_HIDDEN,
            mask: NIS_HIDDEN,
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&hide, &mut plat));
        assert!(st.icons(&plat).is_empty(), "a hidden icon must not be listed");

        // Unrelated state mask bit must leave hidden=true untouched.
        let other_state = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            flags: NIF_STATE,
            mask: 0x02,
            ..Default::default()
        }))
        .unwrap();
        assert!(!st.apply(&other_state, &mut plat));
        assert!(st.icons(&plat).is_empty());

        let unhide = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            flags: NIF_STATE,
            mask: NIS_HIDDEN,
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&unhide, &mut plat));
        assert_eq!(st.icons(&plat).len(), 1, "an unhidden icon must come back");

        let set_ver = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_SETVERSION,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            version: 4,
            ..Default::default()
        }))
        .unwrap();
        assert!(!st.apply(&set_ver, &mut plat));
        assert_eq!(st.entry("h1234:7").unwrap().version, 4);

        let del = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_DELETE,
            cb_size: NID32_V4_SIZE,
            hwnd: HWND,
            uid: 7,
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&del, &mut plat));
        assert!(st.icons(&plat).is_empty());
        assert!(!plat.live_icons.contains_key("h1234:7"));
    }

    #[test]
    fn tray_ignores_icons_it_cannot_click_or_draw() {
        let mut st = TrayState::new();
        let mut plat = FakePlatform::new();

        let no_cb = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x10,
            uid: 1,
            flags: NIF_ICON | NIF_TIP,
            hicon: 0x55,
            tip: "No callback",
            ..Default::default()
        }))
        .unwrap();
        let no_icon = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x11,
            uid: 1,
            flags: NIF_MESSAGE | NIF_TIP,
            callback: 0x401,
            tip: "No icon",
            ..Default::default()
        }))
        .unwrap();
        st.apply(&no_cb, &mut plat);
        st.apply(&no_icon, &mut plat);
        assert!(st.icons(&plat).is_empty());

        // SetVersion on unknown entry does not create one.
        let orphan_ver = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_SETVERSION,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x99,
            uid: 1,
            version: 4,
            ..Default::default()
        }))
        .unwrap();
        assert!(!st.apply(&orphan_ver, &mut plat));
        // The two entries above are tracked (a later NIM_MODIFY may complete them); the orphan is not.
        assert!(st.entry("h99:1").is_none());
    }

    #[test]
    fn an_icon_whose_picture_cannot_be_read_is_still_listed() {
        let mut st = TrayState::new();
        let mut plat = FakePlatform::new();
        plat.unreadable = true;
        plat.exes.insert(0x10, (7, r"C:\app\music.exe".into()));
        let add = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x10,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: 0x401,
            hicon: 0x55,
            tip: "Music",
            ..Default::default()
        }))
        .unwrap();
        st.apply(&add, &mut plat);
        let icons = st.icons(&plat);
        assert_eq!((icons.len(), icons[0].name.as_str(), &icons[0].icon), (1, "Music", &None));
        assert!(st.skipped(&plat).is_empty());
        // What Windows remembers is better than a letter; the real picture is better still.
        plat.snapshots.insert(r"C:\app\music.exe".into(), FakePlatform::dummy_bmp());
        assert!(st.icons(&plat)[0].icon.is_some());
        plat.unreadable = false;
        plat.snapshots.clear();
        assert!(st.apply(&add, &mut plat), "sent again, it is read again");
        assert!(st.icons(&plat)[0].icon.is_some());
    }

    #[test]
    fn skipped_icons_say_why_and_do_not_count_when_they_cannot_be_clicked() {
        let mut st = TrayState::new();
        let mut plat = FakePlatform::new();
        plat.exes.insert(0x10, (7, r"C:\app\half.exe".into()));
        plat.exes.insert(0x11, (8, r"C:\app\shy.exe".into()));
        // The end of an icon whose beginning went past us.
        let tip = BlobSpec {
            op: NIM_MODIFY,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x10,
            flags: NIF_TIP,
            tip: "x",
            ..Default::default()
        };
        let shy = BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x11,
            flags: NIF_MESSAGE | NIF_ICON | NIF_STATE,
            callback: 0x401,
            hicon: 0x55,
            state: NIS_HIDDEN,
            mask: NIS_HIDDEN,
            ..Default::default()
        };
        for spec in [&tip, &shy] {
            st.apply(&parse_notify_data(&blob_32(spec)).unwrap(), &mut plat);
        }
        let mut why: Vec<_> = st.skipped(&plat).into_iter().map(|(_, exe, why)| (exe, why)).collect();
        why.sort();
        assert_eq!(
            why,
            [(r"C:\app\half.exe".into(), "it cannot be clicked"), (r"C:\app\shy.exe".into(), "the program hides it")]
        );
        assert!(!st.has_icon_of(r"c:\app\HALF.exe"));
        assert!(st.has_icon_of(r"c:\app\SHY.exe"));
    }

    fn send(st: &mut TrayState, plat: &mut FakePlatform, spec: BlobSpec) -> bool {
        st.apply(&parse_notify_data(&blob_32(&BlobSpec { cb_size: NID32_V4_SIZE, ..spec })).unwrap(), plat)
    }

    fn found(hwnd: isize, uid: u32) -> Recovered {
        let icon = Some(FakePlatform::dummy_bmp());
        Recovered { hwnd, uid, guid: None, tip: "Spotify".into(), icon, callback: 0, version: 0 }
    }

    #[test]
    fn an_icon_explorer_told_of_is_listed_until_the_program_sends_its_own() {
        let exe = r"C:\app\music.exe";
        let mut plat = FakePlatform::new();
        for hwnd in [0x10, 0x11, 0x12] {
            plat.exes.insert(hwnd, (7, exe.into()));
        }
        plat.exes.insert(0x20, (8, exe.into()));
        let mut st = TrayState::new();
        assert!(!st.recover(found(0, 1), &plat));
        assert!(st.recover(found(0x10, 1), &plat));
        assert!(!st.recover(found(0x10, 1), &plat), "once");
        assert!(st.has_icon_of(exe) && st.skipped(&plat).is_empty());
        let icons = st.icons(&plat);
        assert_eq!((icons.len(), icons[0].name.as_str(), icons[0].icon.is_some()), (1, "Spotify", true));
        // A change without a callback leaves it listed.
        let tip = |hwnd| BlobSpec { op: NIM_MODIFY, hwnd, uid: 1, flags: NIF_TIP, tip: "A song", ..Default::default() };
        assert!(send(&mut st, &mut plat, tip(0x10)));
        assert_eq!(st.icons(&plat)[0].name, "A song");
        // Another running copy has an icon of its own; the same one at another window replaces it.
        let add = |hwnd| BlobSpec {
            op: NIM_ADD,
            hwnd,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: 0x401,
            hicon: 0x55,
            tip: "Real",
            ..Default::default()
        };
        assert!(send(&mut st, &mut plat, add(0x20)));
        assert_eq!(st.len(), 2);
        assert!(send(&mut st, &mut plat, add(0x11)));
        assert_eq!((st.len(), st.entry("h10:1").is_none()), (2, true));
        assert!(!st.recover(found(0x11, 1), &plat), "the program's own word stands");
        assert_eq!(st.entry("h11:1").unwrap().callback, 0x401);
        // The end of an icon whose beginning went past us, then Explorer's answer.
        send(&mut st, &mut plat, tip(0x12));
        assert!(st.recover(found(0x12, 1), &plat));
        assert!(st.icons(&plat).iter().any(|i| i.id == "h12:1" && i.name == "A song"));
        let before = st.deletes();
        assert!(send(&mut st, &mut plat, BlobSpec { op: NIM_DELETE, hwnd: 0x12, uid: 1, ..Default::default() }));
        assert!(st.entry("h12:1").is_none() && st.deletes() > before);
        // Its window is gone.
        assert!(st.recover(found(0x10, 1), &plat) && !st.lost_recovered(&plat));
        plat.alive.insert(0x10, false);
        assert!(st.lost_recovered(&plat) && st.drop_dead(&mut plat));
        assert!(st.entry("h10:1").is_none());
    }

    #[test]
    fn tray_guid_key_and_64_bit_snapshot_fallback() {
        let mut st = TrayState::new();
        let mut plat = FakePlatform::new();
        plat.exes.insert(0x2000, (42, r"C:\Program Files\WireGuard\wireguard.exe".into()));
        plat.descriptions.insert(r"C:\Program Files\WireGuard\wireguard.exe".into(), "WireGuard".into());
        plat.snapshots.insert(r"C:\Program Files\WireGuard\wireguard.exe".into(), FakePlatform::dummy_bmp());

        let guid = [0x01u8; 16];
        // Hidden and no hicon on restart: snapshot fallback still displays it.
        let add64 = parse_notify_data(&blob_64(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID64_V4_SIZE,
            hwnd: 0x2000,
            uid: 1,
            flags: NIF_MESSAGE | NIF_STATE | NIF_GUID,
            callback: 0x402,
            state: NIS_HIDDEN,
            mask: NIS_HIDDEN,
            guid: Some(guid),
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&add64, &mut plat));
        let icons = st.icons(&plat);
        assert_eq!(icons.len(), 1);
        assert_eq!(icons[0].id, format!("g{}", "01".repeat(16)));
        assert_eq!(icons[0].name, "WireGuard");

        // Deleting by GUID removes it even when hwnd differs or is 0.
        let del64 = parse_notify_data(&blob_64(&BlobSpec {
            op: NIM_DELETE,
            cb_size: NID64_V4_SIZE,
            flags: NIF_GUID,
            guid: Some(guid),
            ..Default::default()
        }))
        .unwrap();
        assert!(st.apply(&del64, &mut plat));
        assert!(st.is_empty());
    }

    #[test]
    fn icons_sort_and_drop_dead_windows() {
        let mut st = TrayState::new();
        let mut plat = FakePlatform::new();
        plat.exes.insert(0x100, (10, r"C:\app\alpha.exe".into()));

        let a = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x100,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON,
            callback: 0x400,
            hicon: 0x1,
            ..Default::default()
        }))
        .unwrap();
        let b = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x200,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            callback: 0x400,
            hicon: 0x2,
            tip: "beta",
            ..Default::default()
        }))
        .unwrap();
        let c = parse_notify_data(&blob_32(&BlobSpec {
            op: NIM_ADD,
            cb_size: NID32_V4_SIZE,
            hwnd: 0x300,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON,
            callback: 0x400,
            hicon: 0x3,
            ..Default::default()
        }))
        .unwrap();
        st.apply(&b, &mut plat);
        st.apply(&c, &mut plat);
        st.apply(&a, &mut plat);

        let icons = st.icons(&plat);
        let names: Vec<&str> = icons.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "beta", "Program"]);

        plat.alive.insert(0x200, false);
        assert!(st.drop_dead(&mut plat));
        assert_eq!(st.icons(&plat).len(), 2);
        assert!(plat.dropped.contains(&"h200:1".to_string()));
    }

    #[test]
    fn anchor_falls_back_when_nothing_was_clicked_or_expired() {
        let want = Rect::new(10, 20, 42, 52);
        let click = Rect::new(100, 100, 132, 132);
        let t0 = Instant::now();
        let mut anchor = AnchorState::default();

        assert_eq!(anchor.current(t0, Some(want)), Some(want));
        anchor.set(click, t0);
        assert_eq!(anchor.current(t0 + Duration::from_secs(1), Some(want)), Some(click));
        assert_eq!(anchor.current(t0 + ANCHOR_LIFETIME + Duration::from_secs(1), Some(want)), Some(want));
    }

    #[test]
    fn bus_delivers_events_and_prunes_closed_subscribers() {
        let mut bus = TrayBus::default();
        let rx1 = bus.subscribe();
        let rx2 = bus.subscribe();
        drop(rx2);
        bus.emit(vec![TrayIcon {
            id: "h1:1".into(),
            name: "OneDrive".into(),
            icon: None,
            tooltip: String::new(),
            exe_path: String::new(),
            pid: 1,
        }]);
        let TrayEvent::IconsChanged(list) = rx1.try_recv().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "OneDrive");
        assert_eq!(bus.subscribers.len(), 1);
    }
}
