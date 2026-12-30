//! Whether the clipboard history is on for somebody who never touched its switch, and what they still
//! have to be told about it. Kept in `clipboard_history_intro` beside the switch itself, because Echo
//! 0.51.0 wrote `clipboard_history_enabled: false` for everybody, chosen or not.

use std::path::Path;

use crate::{
    settings::{Settings, Warning},
    settings_store::{self as store, BROKEN_FILE, SETTINGS_FILE},
    update::desk,
};

/// On by itself, and nobody was told yet.
pub const NEW: &str = "new";
/// Told; the window still says once where to turn it off.
pub const HINT: &str = "hint";
/// Chosen, or everything is said. Never asked about again. An empty value: a file of 0.51.0.
pub const DONE: &str = "done";

/// What to tell on the pill, once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// It is off and nobody is known to have chosen that.
    Offer,
    /// It is on by itself and has just kept the first thing.
    Kept,
}

/// Somebody who never had the switch: a new user, or one of Echo 0.50.
pub fn begin(s: &mut Settings) {
    s.clipboard_history_enabled = true;
    s.clipboard_history_intro = NEW.into();
}

/// The setup window with the switch in it was finished.
pub fn chosen(s: &mut Settings) {
    let by_itself = s.clipboard_history_enabled && [NEW, HINT].contains(&s.clipboard_history_intro.as_str());
    s.clipboard_history_intro = if by_itself { HINT } else { DONE }.into();
}

/// The window has a hint to show.
pub fn hints(s: &Settings) -> bool {
    s.clipboard_history_enabled && [NEW, HINT].contains(&s.clipboard_history_intro.as_str())
}

/// Until the first setup is over nothing is kept: people copy an API key there, and the line about
/// the history comes later.
pub fn waits_for_setup(s: &Settings, setup_open: bool) -> bool {
    setup_open && !s.setup_completed && s.clipboard_history_intro == NEW
}

/// `copied`: the history took something since the start.
pub fn due(s: &Settings, copied: bool) -> Option<Notice> {
    match (s.clipboard_history_intro.as_str(), s.clipboard_history_enabled) {
        ("", false) => Some(Notice::Offer),
        (NEW, true) if copied => Some(Notice::Kept),
        _ => None,
    }
}

/// Marks `notice` as told; false when the file does not ask for it (any more), or cannot be read or
/// written: then it must not be shown, or it would come again.
pub fn take(dir: &Path, notice: Notice) -> bool {
    let Ok((s, warnings)) = store::read(dir) else { return false };
    // No file: the import from the old Echo may still have to write the first one.
    let lost = !dir.join(SETTINGS_FILE).exists() || warnings.contains(&Warning::BrokenDocument);
    if lost || due(&s, true) != Some(notice) {
        return false;
    }
    let next = if notice == Notice::Offer { DONE } else { HINT };
    store::update(dir, |s| s.clipboard_history_intro = next.into()).is_ok()
}

/// Something of the history is there or its settings were changed, which only works while it is on.
fn was_on(dir: &Path, s: &Settings) -> bool {
    let d = Settings::default();
    let of = |s: &Settings| (s.clipboard_history_keep.clone(), s.clipboard_pill.clone(), s.clipboard_hotkey.clone());
    let stored = |e: std::fs::DirEntry| e.file_name().to_string_lossy().starts_with("clipboard");
    of(s) != of(&d) || std::fs::read_dir(dir).into_iter().flatten().flatten().any(stored)
}

/// Runs once per start, after the import from the old Echo and before anything reads the settings.
pub fn settle(dir: &Path) -> std::io::Result<()> {
    let (mut s, warnings) = store::read(dir)?;
    let lost = dir.join(BROKEN_FILE).exists();
    if !dir.join(SETTINGS_FILE).exists() {
        // Echo ran here before, so the missing file is not the sign of a new user.
        if lost || dir.join(desk::FILE).exists() || was_on(dir, &s) {
            return Ok(());
        }
        begin(&mut s);
        return store::save(dir, &s);
    }
    let known = s.clipboard_history_enabled || lost || was_on(dir, &s);
    if s.clipboard_history_intro.is_empty() && known && !warnings.contains(&Warning::BrokenDocument) {
        store::update(dir, |s| s.clipboard_history_intro = DONE.into())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-intro-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// The next start with this file: whether the history is on, and what is told with and without a copy.
    fn start(d: &Path) -> (bool, Option<Notice>, Option<Notice>) {
        settle(d).unwrap();
        let s = store::load(d).0;
        (s.clipboard_history_enabled, due(&s, false), due(&s, true))
    }

    /// As 0.51.0 left it: every field, but none of the new one.
    fn of_0_51_0(d: &Path, change: impl FnOnce(&mut Settings)) {
        let mut s = Settings { setup_completed: true, ..Default::default() };
        change(&mut s);
        let mut file: serde_json::Value = serde_json::from_str(&crate::settings::to_json(&s)).unwrap();
        assert!(file.as_object_mut().unwrap().remove("clipboard_history_intro").is_some());
        assert!(file["clipboard_history_enabled"].is_boolean());
        fs::write(d.join(SETTINGS_FILE), file.to_string()).unwrap();
        fs::write(d.join(desk::FILE), "{}").unwrap();
    }

    const NOTHING: (bool, Option<Notice>, Option<Notice>) = (false, None, None);

    #[test]
    fn a_new_user_has_it_on_and_is_told_with_the_first_copy() {
        let d = folder("new");
        assert_eq!(start(&d), (true, None, Some(Notice::Kept)));
        assert_eq!(start(&d), (true, None, Some(Notice::Kept)), "not told yet");
        assert!(!take(&d, Notice::Offer));
        assert!(take(&d, Notice::Kept) && !take(&d, Notice::Kept));
        assert_eq!(start(&d), (true, None, None));
        assert!(hints(&store::load(&d).0), "the window still has its hint");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn the_setup_window_counts_as_told() {
        let mut s = Settings::default();
        begin(&mut s);
        assert!(waits_for_setup(&s, true) && !waits_for_setup(&s, false));
        chosen(&mut s);
        assert!(hints(&s) && !waits_for_setup(&s, true));
        assert_eq!(due(&s, true), None);
        chosen(&mut s);
        assert!(hints(&s), "once more before the window was opened");
        // Off in the setup, also for somebody of 0.51.0.
        for intro in ["", NEW, HINT, DONE] {
            let mut s = Settings { clipboard_history_intro: intro.into(), ..Default::default() };
            chosen(&mut s);
            assert_eq!((s.clipboard_history_enabled, due(&s, true), hints(&s)), (false, None, false), "{intro}");
        }
    }

    #[test]
    fn off_in_0_51_0_stays_off_and_is_offered_once_for_ever() {
        let d = folder("off");
        of_0_51_0(&d, |_| {});
        assert_eq!(start(&d), (false, Some(Notice::Offer), Some(Notice::Offer)));
        // Other settings change nothing about it.
        store::update(&d, |s| s.voice_enabled = false).unwrap();
        assert_eq!(start(&d).1, Some(Notice::Offer));
        assert!(take(&d, Notice::Offer) && !take(&d, Notice::Offer));
        assert_eq!(start(&d), NOTHING);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn on_in_0_51_0_is_left_alone() {
        let d = folder("on");
        of_0_51_0(&d, |s| s.clipboard_history_enabled = true);
        assert_eq!(start(&d), (true, None, None));
        let s = store::load(&d).0;
        assert!(!hints(&s));
        // 0.51.0 once more, which keeps the new key, and off there.
        store::save(&d, &Settings { clipboard_history_enabled: false, ..s }).unwrap();
        assert_eq!(start(&d), NOTHING);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn traces_of_a_history_that_was_on_say_that_it_was_turned_off() {
        let d = folder("traces");
        of_0_51_0(&d, |s| s.clipboard_history_keep = "7d".into());
        assert_eq!(start(&d), NOTHING);
        of_0_51_0(&d, |_| {});
        fs::create_dir_all(d.join("clipboard")).unwrap();
        assert_eq!(start(&d), NOTHING);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn off_by_hand_is_for_good() {
        let d = folder("by-hand");
        assert!(start(&d).0);
        store::update(&d, |s| s.clipboard_history_enabled = false).unwrap();
        assert_eq!(start(&d), NOTHING);
        // An import does not run over it, and neither does another start of the setup.
        store::update(&d, chosen).unwrap();
        assert_eq!(start(&d), NOTHING);
        store::update(&d, |s| s.clipboard_history_enabled = true).unwrap();
        assert_eq!(start(&d), (true, None, None));
        assert!(!hints(&store::load(&d).0), "on by hand");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_lost_file_turns_nothing_on_and_asks_nothing() {
        let d = folder("broken");
        for text in ["", "{\"clipboard_history_enabled\": fal", "[]", "\u{0}\u{0}"] {
            fs::write(d.join(SETTINGS_FILE), text).unwrap();
            settle(&d).unwrap();
            assert_eq!(fs::read_to_string(d.join(SETTINGS_FILE)).unwrap(), text, "left for the backup");
            assert!(!store::load(&d).0.clipboard_history_enabled);
            assert!(!take(&d, Notice::Offer));
            store::update(&d, |s| s.voice_enabled = false).unwrap();
            assert_eq!(start(&d), NOTHING, "{text}");
            fs::remove_file(d.join(BROKEN_FILE)).unwrap();
        }
        // Not text at all.
        fs::write(d.join(SETTINGS_FILE), [0xff, 0xfe, 0x00]).unwrap();
        store::update(&d, |_| {}).unwrap();
        assert!(d.join(BROKEN_FILE).exists());
        assert_eq!(start(&d), NOTHING);
        // The switch itself is unreadable.
        let d2 = folder("field");
        fs::write(d2.join(SETTINGS_FILE), r#"{"clipboard_history_enabled":"yes"}"#).unwrap();
        assert!(!start(&d2).0);
        // The file is gone, but Echo was here.
        let d3 = folder("gone");
        fs::write(d3.join(desk::FILE), "{}").unwrap();
        assert!(!start(&d3).0 && !take(&d3, Notice::Offer) && !d3.join(SETTINGS_FILE).exists());
        // It is there and cannot be read: nothing is written over it either.
        let d4 = folder("locked");
        fs::create_dir_all(d4.join(SETTINGS_FILE)).unwrap();
        assert!(settle(&d4).is_err() && !take(&d4, Notice::Offer));
        assert!(store::update(&d4, |_| {}).is_err());
        assert!(!store::load(&d4).0.clipboard_history_enabled);
        for d in [d, d2, d3, d4] {
            let _ = fs::remove_dir_all(d);
        }
    }
}
