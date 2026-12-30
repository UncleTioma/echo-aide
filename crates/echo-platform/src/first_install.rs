//! What the first-run wizard does with a program the user downloaded and started: installs it in the
//! usual folder and says which copy goes on.

use std::path::{Path, PathBuf};

use echo_core::update::SemVer;

use crate::adopt;
use crate::icons::lnk;
use crate::install::{self, same_path, InstallError, InstallOptions, EXE_NAME, SHORTCUT_NAME};

/// Whether the wizard may install `exe`. Not a copy with its own data folder (a second Echo, tests) and
/// not one from cargo's output folder: trying a build must not replace the Echo its author uses.
/// `--install` still does.
pub fn allowed(exe: &Path) -> bool {
    let own_data = std::env::var_os("ECHO_HOME").is_some_and(|v| !v.is_empty());
    !own_data && !crate::quiet::quiet() && !is_build_output(exe)
}

/// Whether `exe` is allowed to install and no installed copy is in place yet.
pub fn missing(exe: &Path) -> bool {
    allowed(exe) && install::installed_exe_path_from_env().is_some_and(|installed| is_missing(exe, &installed))
}

fn is_missing(exe: &Path, installed: &Path) -> bool {
    !same_path(exe, installed) && !installed.is_file()
}

/// Cargo keeps `.rustc_info.json` in its target folder: `target/<profile>/x.exe` or
/// `target/<triple>/<profile>/x.exe`.
fn is_build_output(exe: &Path) -> bool {
    exe.ancestors().skip(2).take(2).any(|dir| dir.join(".rustc_info.json").is_file())
}

/// Installs `exe` for the current user. `Some`: go on from this other copy; `None`: `exe` is already it.
/// `first`: the user goes through setup for the first time.
pub fn install(exe: &Path, version: &str, autostart: bool, first: bool) -> Result<Option<PathBuf>, InstallError> {
    let mut opts = InstallOptions::for_current_user(exe.to_path_buf(), version, autostart)?;
    opts.desktop_dir = install::desktop_dir();
    let old = adopt::old_installed_exe_from_env();
    install_with(opts, old.as_deref(), first, |exe| crate::update::version_of(exe).ok(), install::install_patiently)
}

fn install_with(
    mut opts: InstallOptions,
    old_installed: Option<&Path>,
    first: bool,
    version_of: impl Fn(&Path) -> Option<SemVer>,
    run: impl Fn(&InstallOptions) -> Result<install::InstallOutcome, InstallError>,
) -> Result<Option<PathBuf>, InstallError> {
    let exe = opts.source_exe.clone();
    let installed = opts.install_dir.join(EXE_NAME);
    let (here, fresh) = (same_path(&exe, &installed), !installed.is_file());
    if !here {
        if let Some(have) = adopt::not_older(&opts, version_of) {
            opts.source_exe = installed.clone();
            opts.version = have.to_string();
        }
    }
    // The old Echo always made a desktop shortcut. Going through setup again does not bring back one the
    // user deleted, and a link of that name to some other program is not ours.
    opts.desktop_dir = opts.desktop_dir.filter(|dir| {
        let link = dir.join(SHORTCUT_NAME);
        if !link.exists() {
            return first || fresh;
        }
        lnk::read(&link).is_some_and(|l| {
            let target = Path::new(&l.target);
            !target.exists()
                || [Some(&*exe), Some(&*installed), old_installed].iter().flatten().any(|p| same_path(target, p))
        })
    });
    match run(&opts) {
        Ok(out) => Ok((!here).then_some(out.installed_exe)),
        Err(e) => {
            if fresh {
                undo(&opts, &installed);
            }
            Err(e)
        }
    }
}

/// Takes back an install that failed half way where there was none before. Autostart is its last step,
/// so it was not reached.
fn undo(opts: &InstallOptions, installed: &Path) {
    for dir in [&opts.start_menu_dir, &opts.desktop_dir].into_iter().flatten() {
        let _ = install::remove_shortcut_if_points_to(&dir.join(SHORTCUT_NAME), installed);
    }
    let _ = install::delete_uninstall_entry(&opts.uninstall_subkey);
    let _ = std::fs::remove_file(installed);
    let _ = std::fs::remove_dir(&opts.install_dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{is_autostart_enabled_at, reg_read_sz_hkcu, AUTOSTART_VALUE};
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A user's folders and a registry key of their own. Programs are text files with their version.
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
            let root = std::env::temp_dir().join(format!("echo-first-install-{id}"));
            let _ = fs::remove_dir_all(&root);
            for dir in ["Downloads", "Desktop", "StartMenu"] {
                fs::create_dir_all(root.join(dir)).unwrap();
            }
            Self { root, key: format!(r"Software\EchoAideTest_first_{id}") }
        }

        fn downloaded(&self, version: &str) -> PathBuf {
            let exe = self.root.join("Downloads/echo-aide (1).exe");
            fs::write(&exe, version).unwrap();
            exe
        }

        fn installed(&self) -> PathBuf {
            install::installed_exe_path(Some(self.root.as_os_str())).unwrap()
        }

        fn put_installed(&self, version: &str) {
            fs::create_dir_all(self.installed().parent().unwrap()).unwrap();
            fs::write(self.installed(), version).unwrap();
        }

        fn opts(&self, exe: &Path, autostart: bool) -> InstallOptions {
            InstallOptions {
                source_exe: exe.into(),
                install_dir: self.installed().parent().unwrap().into(),
                start_menu_dir: Some(self.root.join("StartMenu")),
                desktop_dir: Some(self.root.join("Desktop")),
                version: fs::read_to_string(exe).unwrap(),
                autostart,
                register_uninstall: true,
                uninstall_subkey: format!(r"{}\Uninstall", self.key),
                run_subkey: format!(r"{}\Run", self.key),
                notify_shell: false,
            }
        }

        fn go(&self, opts: InstallOptions, first: bool) -> Result<Option<PathBuf>, InstallError> {
            let version = |exe: &Path| SemVer::parse(&fs::read_to_string(exe).ok()?).ok();
            install_with(opts, None, first, version, install::install)
        }

        fn autostart(&self) -> bool {
            is_autostart_enabled_at(&format!(r"{}\Run", self.key), AUTOSTART_VALUE)
        }

        fn version_entry(&self) -> Option<String> {
            reg_read_sz_hkcu(&format!(r"{}\Uninstall", self.key), "DisplayVersion")
        }

        fn link(&self, dir: &str) -> PathBuf {
            self.root.join(dir).join(SHORTCUT_NAME)
        }

        fn leads_to(&self, dir: &str, exe: &Path) -> bool {
            lnk::read(&self.link(dir)).is_some_and(|l| same_path(Path::new(&l.target), exe))
        }
    }

    #[test]
    fn a_downloaded_echo_is_installed_and_goes_on_from_there() {
        let pc = Pc::new();
        let exe = pc.downloaded("0.51.0");
        let next = pc.go(pc.opts(&exe, true), true).unwrap().expect("another copy goes on");
        assert!(same_path(&next, &pc.installed()));
        assert_eq!(fs::read_to_string(pc.installed()).unwrap(), "0.51.0");
        assert!(pc.leads_to("Desktop", &next) && pc.leads_to("StartMenu", &next));
        assert_eq!(pc.version_entry().as_deref(), Some("0.51.0"));
        assert!(pc.autostart() && exe.exists());
    }

    #[test]
    fn the_installed_copy_only_takes_the_choices() {
        let pc = Pc::new();
        pc.put_installed("0.51.0");
        assert_eq!(pc.go(pc.opts(&pc.installed(), true), true).unwrap(), None);
        assert!(pc.autostart() && pc.link("Desktop").exists());
        // Setup once more, with the desktop shortcut deleted meanwhile.
        fs::remove_file(pc.link("Desktop")).unwrap();
        assert_eq!(pc.go(pc.opts(&pc.installed(), false), false).unwrap(), None);
        assert!(!pc.autostart() && !pc.link("Desktop").exists());
    }

    #[test]
    fn an_older_installed_copy_is_replaced_and_a_newer_one_stays() {
        let pc = Pc::new();
        let exe = pc.downloaded("0.52.0");
        pc.put_installed("0.51.0");
        assert!(pc.go(pc.opts(&exe, true), true).unwrap().is_some());
        assert_eq!(fs::read_to_string(pc.installed()).unwrap(), "0.52.0");

        pc.put_installed("0.53.0");
        assert!(pc.go(pc.opts(&exe, true), true).unwrap().is_some(), "the newer copy goes on");
        assert_eq!(fs::read_to_string(pc.installed()).unwrap(), "0.53.0");
        assert_eq!(pc.version_entry().as_deref(), Some("0.53.0"));

        // What does not say its version is broken, or not Echo.
        pc.put_installed("damaged");
        pc.go(pc.opts(&exe, true), true).unwrap();
        assert_eq!(fs::read_to_string(pc.installed()).unwrap(), "0.52.0");
    }

    #[test]
    fn a_failure_leaves_nothing_behind_and_can_be_repeated() {
        let pc = Pc::new();
        let exe = pc.downloaded("0.51.0");
        // The Start menu folder cannot be made: the program is copied by then.
        let mut opts = pc.opts(&exe, true);
        opts.start_menu_dir = Some(exe.join("StartMenu"));
        assert!(pc.go(opts, true).is_err());
        assert!(!pc.installed().parent().unwrap().exists());
        assert!(!pc.autostart() && pc.version_entry().is_none());
        assert!(exe.exists());
        assert!(pc.go(pc.opts(&exe, true), true).unwrap().is_some());

        // An upgrade that fails keeps the Echo that was there.
        let mut opts = pc.opts(&pc.downloaded("0.52.0"), true);
        opts.start_menu_dir = Some(exe.join("StartMenu"));
        assert!(pc.go(opts, true).is_err());
        assert!(pc.installed().exists() && pc.link("Desktop").exists());
    }

    #[test]
    fn a_desktop_link_to_another_program_is_left_alone() {
        let pc = Pc::new();
        let (exe, other) = (pc.downloaded("0.51.0"), pc.root.join("other.exe"));
        fs::write(&other, "x").unwrap();
        install::create_shortcut(&pc.link("Desktop"), &other, &pc.root, "Other", "").unwrap();
        pc.go(pc.opts(&exe, true), true).unwrap();
        assert!(pc.leads_to("Desktop", &other));
        // Its program is gone: the link is dead and ours to replace.
        fs::remove_file(&other).unwrap();
        pc.go(pc.opts(&exe, true), true).unwrap();
        assert!(pc.leads_to("Desktop", &pc.installed()));
    }

    #[test]
    fn a_build_is_told_from_a_download() {
        let pc = Pc::new();
        let target = pc.root.join("target");
        fs::create_dir_all(target.join("x86_64-pc-windows-msvc/release")).unwrap();
        fs::write(target.join(".rustc_info.json"), "{}").unwrap();
        assert!(is_build_output(&target.join("release/echo-aide.exe")));
        assert!(is_build_output(&target.join("x86_64-pc-windows-msvc/release/echo-aide.exe")));
        assert!(!is_build_output(&pc.root.join("Downloads/echo-aide.exe")));
        assert!(!is_build_output(&pc.installed()));
        assert!(!allowed(&pc.installed()), "tests never install");
    }

    #[test]
    fn installed_copy_is_detected() {
        let pc = Pc::new();
        let exe = pc.downloaded("0.51.0");
        let installed = pc.installed();
        assert!(is_missing(&exe, &installed));
        assert!(!is_missing(&installed, &installed));

        pc.put_installed("0.51.0");
        assert!(!is_missing(&exe, &installed));
        assert!(!is_missing(&installed, &installed));
    }
}
