//! The first start after the old (Go) Echo updated itself to this program.
//!
//! Its updater renames its own exe to `<name>.old`, puts the downloaded file in its place and starts it
//! without arguments. So we wake up as `%LOCALAPPDATA%\Programs\EchoAssistant\echo.exe` (or wherever a
//! portable copy lay), unknown to "Installed apps" and to our own uninstaller. We install ourselves in
//! the usual folder, take over autostart and the shortcuts, and go on from there. The exe in the old
//! place stays: a link pinned to it only leads to the installed copy.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use echo_core::paths;
use echo_core::update::{hash_hex, SemVer};

use crate::install::{self, same_path, InstallError, InstallOptions, AUTOSTART_VALUE, LEGACY_AUTOSTART_VALUE};

/// In the data folder: the exe left in the old place and its hash.
const RECORD: &str = "old-echo.txt";

/// `%LOCALAPPDATA%\Programs\EchoAssistant\echo.exe`, where the old Echo installs itself.
pub fn old_installed_exe(local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    let base = local_app_data.filter(|s| !s.is_empty())?;
    Some(Path::new(base).join("Programs").join("EchoAssistant").join("echo.exe"))
}

pub(crate) fn old_installed_exe_from_env() -> Option<PathBuf> {
    old_installed_exe(std::env::var_os("LOCALAPPDATA").as_deref())
}

/// The old program, as its updater left it: `<name>.old`, or `<name>.<digits>.old` if that was locked.
/// Our own updates name their backup `<stem>.old.exe`.
fn backups(exe: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name().and_then(OsStr::to_str)) else {
        return Vec::new();
    };
    let name = name.to_lowercase();
    let is_backup = |file: &str| {
        let file = file.to_lowercase();
        let middle = file.strip_prefix(&name).and_then(|rest| rest.strip_suffix(".old"));
        middle.is_some_and(|m| {
            m.is_empty() || m.strip_prefix('.').is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
    };
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().filter(|e| e.file_name().to_str().is_some_and(is_backup)).map(|e| e.path()).collect()
}

/// Did the old Echo's updater put `exe` where it is?
pub fn is_from_old_echo(exe: &Path, installed: &Path, old_installed: Option<&Path>) -> bool {
    !same_path(exe, installed) && (old_installed.is_some_and(|o| same_path(exe, o)) || !backups(exe).is_empty())
}

/// [`is_from_old_echo`] for this process.
pub fn needed(exe: &Path) -> bool {
    // A copy with its own data folder (tests, a second Echo) must not move the user's program.
    if std::env::var_os("ECHO_HOME").is_some_and(|v| !v.is_empty()) || crate::quiet::quiet() {
        return false;
    }
    install::installed_exe_path_from_env()
        .is_some_and(|installed| is_from_old_echo(exe, &installed, old_installed_exe_from_env().as_deref()))
}

/// Installs `exe` with the user's autostart choice and shortcuts; returns the exe to go on with.
pub fn take_over(exe: &Path, version: &str, data_dir: &Path) -> Result<PathBuf, InstallError> {
    let mut opts = InstallOptions::for_current_user(exe.to_path_buf(), version, false)?;
    opts.desktop_dir = install::desktop_dir();
    let old = old_installed_exe_from_env();
    take_over_with(opts, old.as_deref(), data_dir, |exe| crate::update::version_of(exe).ok())
}

/// The version already in the install folder, if `opts` would not bring a newer one.
pub(crate) fn not_older(opts: &InstallOptions, version_of: impl Fn(&Path) -> Option<SemVer>) -> Option<SemVer> {
    let installed = opts.install_dir.join(install::EXE_NAME);
    let have = if installed.is_file() { version_of(&installed) } else { None };
    have.filter(|have| SemVer::parse(&opts.version).is_ok_and(|ours| *have >= ours))
}

/// `opts.desktop_dir` is where a shortcut is replaced if there is one; `opts.autostart` is found out here.
fn take_over_with(
    mut opts: InstallOptions,
    old_installed: Option<&Path>,
    data_dir: &Path,
    version_of: impl Fn(&Path) -> Option<SemVer>,
) -> Result<PathBuf, InstallError> {
    let exe = opts.source_exe.clone();
    let installed = opts.install_dir.join(install::EXE_NAME);
    // Later updates changed only the installed copy: an old link must not bring it back.
    if let Some(have) = not_older(&opts, version_of) {
        if record(data_dir).is_some_and(|(path, _)| same_path(&path, &exe)) {
            return Ok(installed);
        }
        opts.source_exe = installed.clone();
        opts.version = have.to_string();
    }
    opts.autostart = [AUTOSTART_VALUE, LEGACY_AUTOSTART_VALUE]
        .iter()
        .any(|name| install::is_autostart_enabled_at(&opts.run_subkey, name));
    opts.desktop_dir = opts.desktop_dir.filter(|dir| {
        let link = crate::icons::lnk::read(&dir.join(install::SHORTCUT_NAME));
        link.is_some_and(|l| {
            let target = Path::new(&l.target);
            same_path(target, &exe) || old_installed.is_some_and(|o| same_path(target, o))
        })
    });
    let out = install::install(&opts)?;
    let _ = install::reg_delete_value_hkcu(&opts.run_subkey, LEGACY_AUTOSTART_VALUE);
    let hash = hash_hex(&fs::read(&exe)?);
    fs::write(data_dir.join(RECORD), format!("{}\n{hash}\n", exe.display()))?;
    Ok(out.installed_exe)
}

/// Starts the installed copy; the caller leaves.
pub fn start_installed(exe: &Path) -> io::Result<()> {
    // The old folder must not stay in use as its current one.
    Command::new(exe).current_dir(exe.parent().unwrap_or(exe)).spawn().map(drop)
}

fn record(data_dir: &Path) -> Option<(PathBuf, String)> {
    let text = fs::read_to_string(data_dir.join(RECORD)).ok()?;
    let mut lines = text.lines();
    Some((PathBuf::from(lines.next()?), lines.next()?.to_owned()))
}

/// At every start of the installed copy: after an update "Installed apps" learns the new version, and
/// the old Go program, kept until then as the way back, goes.
pub fn after_start(exe: &Path, version: &str) {
    let installed = install::installed_exe_path_from_env();
    if crate::quiet::quiet() || !installed.is_some_and(|i| same_path(exe, &i)) {
        return;
    }
    if let Some(dir) = paths::data_dir_from_env() {
        after_start_with(install::UNINSTALL_REG_PATH, exe, version, &dir);
    }
}

fn after_start_with(uninstall_subkey: &str, exe: &Path, version: &str, data_dir: &Path) {
    let known = install::reg_read_sz_hkcu(uninstall_subkey, "DisplayVersion");
    if known.is_none_or(|v| v == version) {
        return;
    }
    let dir = exe.parent().unwrap_or(exe).to_path_buf();
    let entry = install::UninstallEntry::for_exe(exe.to_path_buf(), dir, version);
    if let Err(e) = install::write_uninstall_entry(uninstall_subkey, &entry) {
        crate::warn!("installed apps: {e}");
    }
    if let Some((old, _)) = record(data_dir) {
        backups(&old).iter().for_each(|b| drop(fs::remove_file(b)));
    }
}

/// Part of the uninstall: what [`take_over`] left in the old place. A portable copy stays with the user.
pub fn remove_leftovers(data_dir: &Path) {
    remove_leftovers_with(data_dir, old_installed_exe_from_env().as_deref());
}

fn remove_leftovers_with(data_dir: &Path, old_installed: Option<&Path>) {
    let Some((old, hash)) = record(data_dir) else { return };
    // The user may have put the old Echo back there; that one is not ours to delete.
    if fs::read(&old).is_ok_and(|bytes| hash_hex(&bytes) != hash) {
        return;
    }
    backups(&old).iter().for_each(|b| drop(fs::remove_file(b)));
    if old_installed.is_some_and(|o| same_path(&old, o)) {
        let _ = fs::remove_file(&old);
        if let Some(dir) = old.parent() {
            let _ = fs::remove_dir(dir);
        }
    }
    let _ = fs::remove_file(data_dir.join(RECORD));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{is_autostart_enabled_at, reg_read_sz_hkcu, set_autostart_at, SHORTCUT_NAME};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A user's folders and a registry key of their own.
    struct Pc {
        root: PathBuf,
        key: String,
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = install::delete_uninstall_entry(&self.key);
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    impl Pc {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let id = format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
            let root = std::env::temp_dir().join(format!("echo-adopt-{id}"));
            let _ = fs::remove_dir_all(&root);
            for dir in ["Programs/EchoAssistant", "Data", "Desktop", "StartMenu", "Portable"] {
                fs::create_dir_all(root.join(dir)).unwrap();
            }
            Self { root, key: format!(r"Software\EchoAideTest_adopt_{id}") }
        }

        fn old(&self) -> PathBuf {
            old_installed_exe(Some(self.root.as_os_str())).unwrap()
        }

        fn installed(&self) -> PathBuf {
            install::installed_exe_path(Some(self.root.as_os_str())).unwrap()
        }

        fn data(&self) -> PathBuf {
            self.root.join("Data")
        }

        fn run(&self) -> String {
            format!(r"{}\Run", self.key)
        }

        fn uninstall(&self) -> String {
            format!(r"{}\Uninstall", self.key)
        }

        /// What the old updater does (`ApplyUpdate`): move aside, put the new one in place.
        fn go_updates(&self, exe: &Path, new: &str) {
            fs::rename(exe, format!("{}.old", exe.display())).unwrap();
            fs::write(exe, new).unwrap();
        }

        /// Programs are text files here: "rust 0.51.0".
        fn take_over(&self, exe: &Path) -> PathBuf {
            let version = fs::read_to_string(exe).unwrap().trim_start_matches("rust ").to_owned();
            let opts = InstallOptions {
                source_exe: exe.into(),
                install_dir: self.installed().parent().unwrap().into(),
                start_menu_dir: Some(self.root.join("StartMenu")),
                desktop_dir: Some(self.root.join("Desktop")),
                version,
                autostart: false,
                register_uninstall: true,
                uninstall_subkey: self.uninstall(),
                run_subkey: self.run(),
                notify_shell: false,
            };
            take_over_with(opts, Some(&self.old()), &self.data(), |exe| {
                SemVer::parse(fs::read_to_string(exe).ok()?.strip_prefix("rust ")?).ok()
            })
            .unwrap()
        }

        fn target(&self, link: &str) -> PathBuf {
            PathBuf::from(crate::icons::lnk::read(&self.root.join(link).join(SHORTCUT_NAME)).unwrap().target)
        }

        fn shortcut(&self, dir: &str, exe: &Path) {
            install::create_shortcut(&self.root.join(dir).join(SHORTCUT_NAME), exe, &self.root, "Echo", "").unwrap();
        }
    }

    #[test]
    fn an_installed_old_echo_becomes_an_installed_new_one() {
        let pc = Pc::new();
        let (old, new) = (pc.old(), pc.installed());
        fs::write(&old, "go 0.50.0").unwrap();
        set_autostart_at(&pc.run(), AUTOSTART_VALUE, &old, true).unwrap();
        pc.shortcut("Desktop", &old);
        pc.shortcut("StartMenu", &old);
        pc.go_updates(&old, "rust 0.51.0");
        assert!(is_from_old_echo(&old, &new, Some(&old)));
        assert_eq!(backups(&old), [pc.root.join("Programs/EchoAssistant/echo.exe.old")]);

        assert!(same_path(&pc.take_over(&old), &new));
        assert_eq!(fs::read_to_string(&new).unwrap(), "rust 0.51.0");
        assert_eq!(reg_read_sz_hkcu(&pc.run(), AUTOSTART_VALUE), Some(format!("\"{}\"", new.display())));
        assert!(same_path(&pc.target("Desktop"), &new) && same_path(&pc.target("StartMenu"), &new));
        assert_eq!(reg_read_sz_hkcu(&pc.uninstall(), "DisplayVersion").as_deref(), Some("0.51.0"));
        assert!(!is_from_old_echo(&new, &new, Some(&old)), "the installed copy goes on, no circle");

        // The same version starts again: the way back to Go stays. The next version drops it.
        after_start_with(&pc.uninstall(), &new, "0.51.0", &pc.data());
        assert_eq!(backups(&old).len(), 1);
        fs::write(&new, "rust 0.51.1").unwrap();
        after_start_with(&pc.uninstall(), &new, "0.51.1", &pc.data());
        assert!(backups(&old).is_empty());
        assert_eq!(reg_read_sz_hkcu(&pc.uninstall(), "DisplayVersion").as_deref(), Some("0.51.1"));

        // A link pinned to the old place leads to the updated copy and does not undo the update.
        assert!(is_from_old_echo(&old, &new, Some(&old)));
        assert!(same_path(&pc.take_over(&old), &new));
        assert_eq!(fs::read_to_string(&new).unwrap(), "rust 0.51.1");

        remove_leftovers_with(&pc.data(), Some(&old));
        assert!(!old.parent().unwrap().exists());
        assert_eq!(fs::read_dir(pc.data()).unwrap().count(), 0);
    }

    #[test]
    fn a_portable_old_echo_is_installed_and_choices_stay() {
        let pc = Pc::new();
        let (portable, new) = (pc.root.join("Portable/echo-aide_v0.50.0.exe"), pc.installed());
        let other = pc.root.join("other.exe");
        fs::write(&other, "x").unwrap();
        pc.shortcut("Desktop", &other);
        fs::write(&portable, "rust 0.51.0").unwrap();
        assert!(!is_from_old_echo(&portable, &new, Some(&pc.old())), "just a portable copy of ours");
        pc.go_updates(&portable, "rust 0.51.0");
        // An installed newer copy (the user tried the new Echo before) wins.
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        fs::write(&new, "rust 0.52.0").unwrap();

        assert!(is_from_old_echo(&portable, &new, Some(&pc.old())));
        assert!(same_path(&pc.take_over(&portable), &new));
        assert_eq!(fs::read_to_string(&new).unwrap(), "rust 0.52.0");
        assert_eq!(reg_read_sz_hkcu(&pc.uninstall(), "DisplayVersion").as_deref(), Some("0.52.0"));
        assert!(!is_autostart_enabled_at(&pc.run(), AUTOSTART_VALUE), "autostart was off");
        assert!(same_path(&pc.target("Desktop"), &other), "not our shortcut");

        remove_leftovers_with(&pc.data(), Some(&pc.old()));
        assert!(portable.exists() && backups(&portable).is_empty());
    }

    #[test]
    fn autostart_of_the_first_name_is_kept_and_a_restored_go_echo_is_not_deleted() {
        let pc = Pc::new();
        let old = pc.old();
        fs::write(&old, "go 0.50.0").unwrap();
        set_autostart_at(&pc.run(), LEGACY_AUTOSTART_VALUE, &old, true).unwrap();
        pc.go_updates(&old, "rust 0.51.0");
        pc.take_over(&old);
        assert!(is_autostart_enabled_at(&pc.run(), AUTOSTART_VALUE));
        assert!(!is_autostart_enabled_at(&pc.run(), LEGACY_AUTOSTART_VALUE));

        fs::rename(format!("{}.old", old.display()), &old).unwrap();
        remove_leftovers_with(&pc.data(), Some(&old));
        assert_eq!(fs::read_to_string(&old).unwrap(), "go 0.50.0");
    }

    #[test]
    fn only_the_old_updaters_names_are_backups() {
        let pc = Pc::new();
        let exe = pc.root.join("Portable/echo-aide.exe");
        for name in ["echo-aide.exe.old", "echo-aide.exe.123.old", "echo-aide.old.exe", "echo-aide.exe.x.old", "a.old"]
        {
            fs::write(pc.root.join("Portable").join(name), "x").unwrap();
        }
        assert_eq!(backups(&exe).len(), 2);
    }
}
