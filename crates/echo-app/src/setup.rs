//! `--install`, `--uninstall` and what the first-run wizard installs: thin wiring around
//! `echo_platform::install`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use echo_core::{paths, update::flow};
use echo_platform::{adopt, claude_status, console, first_install, info, install, instance, taskbar, warn};

use crate::cli::{self, Command};
use crate::shell::wizard_ui::Installer;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Asks running copies of this data folder to quit and waits; `Ok(true)` if a normal one was running.
fn quit_running(dir: &Path, forward: fn(&Command, &str) -> i32) -> Result<bool, String> {
    let normal = paths::instance_key(dir);
    let trial = format!("{normal}{}", cli::TRY_SUFFIX);
    let mut was_normal = false;
    for key in [&normal, &trial] {
        if !instance::exists(key) {
            continue;
        }
        was_normal |= key == &normal;
        forward(&Command::Quit, key);
        let end = Instant::now() + Duration::from_secs(10);
        while instance::exists(key) {
            if Instant::now() >= end {
                return Err("Echo is still running; quit it first".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(was_normal)
}

fn report(result: Result<String, String>) -> i32 {
    match result {
        Ok(text) => {
            console::print(&format!("echo: {text}\n"), false);
            0
        }
        Err(e) => {
            console::print(&format!("echo: {e}\n"), true);
            1
        }
    }
}

/// A first install turns autostart on; a reinstall keeps the user's choice.
pub fn install(dir: &Path, forward: fn(&Command, &str) -> i32) -> i32 {
    report((|| {
        let source = std::env::current_exe().map_err(|e| e.to_string())?;
        let installed = install::installed_exe_path_from_env().ok_or("LOCALAPPDATA is not set")?;
        let autostart = !installed.exists() || install::is_autostart_enabled();
        let restart = quit_running(dir, forward)?;
        let opts = install::InstallOptions::for_current_user(source, VERSION, autostart).map_err(|e| e.to_string())?;
        let out = install::install_patiently(&opts).map_err(|e| e.to_string())?;
        if restart {
            std::process::Command::new(&out.installed_exe).spawn().map_err(|e| e.to_string())?;
        }
        Ok(format!("installed to {}", out.installed_exe.display()))
    })())
}

/// The copy the wizard installed from this one.
static INSTALLED: Mutex<Option<PathBuf>> = Mutex::new(None);
/// The copy to start once this one is gone.
static NEXT: Mutex<Option<PathBuf>> = Mutex::new(None);

fn slot(cell: &Mutex<Option<PathBuf>>) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
    cell.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this copy is not installed yet and nothing is in the install folder.
pub fn needs_install(try_mode: bool) -> bool {
    !try_mode && std::env::current_exe().is_ok_and(|exe| first_install::missing(&exe))
}

/// Installs the running program for the wizard.
pub struct FirstInstall {
    first: bool,
}

/// `None` when this copy must not be installed, see [`first_install::allowed`].
pub fn installer(try_mode: bool, setup_completed: bool) -> Option<FirstInstall> {
    let exe = std::env::current_exe().ok()?;
    if try_mode || !first_install::allowed(&exe) {
        return None;
    }
    Some(FirstInstall { first: !setup_completed || first_install::missing(&exe) })
}

impl Installer for FirstInstall {
    fn autostart(&self) -> bool {
        self.first || install::is_autostart_enabled()
    }

    fn install(&self, autostart: bool) -> Result<Option<PathBuf>, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let next = first_install::install(&exe, VERSION, autostart, self.first).map_err(|e| {
            warn!("setup: not installed: {e}");
            e.to_string()
        })?;
        info!("setup: installed, going on from {}", next.as_deref().unwrap_or(&exe).display());
        slot(&INSTALLED).clone_from(&next);
        Ok(next)
    }

    fn installed(&self) -> Option<PathBuf> {
        slot(&INSTALLED).clone()
    }

    fn stay(&self, autostart: bool) {
        if let Err(e) = crate::shell::dialogs::set_autostart(autostart) {
            warn!("setup: autostart: {e}");
        }
    }
}

/// Quits this copy; `main` starts `exe` when the taskbar is back and the single-instance lock is free.
pub fn go_on_from(exe: PathBuf) {
    *slot(&NEXT) = Some(exe);
    echo_platform::msgwin::request_quit(0);
}

/// The last thing a leaving copy does.
pub fn start_next() {
    let Some(exe) = slot(&NEXT).take() else { return };
    info!("going on from {}", exe.display());
    if let Err(e) = adopt::start_installed(&exe) {
        warn!("cannot start it: {e}; starting this copy again");
        if let Err(e) = std::env::current_exe().and_then(|own| adopt::start_installed(&own)) {
            warn!("cannot start again: {e}");
        }
    }
}

/// Started by the old Echo's updater in its place: installs this program and starts it from there.
/// True: the installed copy goes on. A failure leaves this copy running; the next start tries again.
pub fn adopt(dir: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    if !adopt::needed(&exe) {
        return false;
    }
    crate::init_logging(dir);
    info!("updated from the old Echo at {}", exe.display());
    if !taskbar::coexist::wait_until_old_left(Duration::from_secs(20)) {
        warn!("the old Echo is still running");
    }
    let started = adopt::take_over(&exe, VERSION, dir)
        .map_err(|e| e.to_string())
        .and_then(|installed| adopt::start_installed(&installed).map_err(|e| e.to_string()));
    match started {
        Ok(()) => true,
        Err(e) => {
            warn!("cannot move to the install folder, going on here: {e}");
            false
        }
    }
}

/// Removes the program; the data folder stays unless `purge`.
pub fn uninstall(dir: &Path, purge: bool, forward: fn(&Command, &str) -> i32) -> i32 {
    report((|| {
        quit_running(dir, forward)?;
        // Before the program goes: Claude Code would call a file that is not there.
        if let Err(e) = claude_status::disconnect(dir) {
            console::print(&format!("echo: Claude Code's status line still names Echo: {e:?}\n"), true);
        }
        // The install folder cannot be removed while it is the current one.
        let _ = std::env::set_current_dir(std::env::temp_dir());
        let opts = install::UninstallOptions::for_current_user(Some(dir.to_path_buf())).map_err(|e| e.to_string())?;
        flow::cleanup_leftovers(&opts.install_dir.join(install::EXE_NAME));
        install::uninstall(&opts).map_err(|e| e.to_string())?;
        adopt::remove_leftovers(dir);
        if !purge {
            return Ok(format!("uninstalled; your data is kept in {}", dir.display()));
        }
        // The journal is the only memory of a taskbar that is still hidden.
        if taskbar::journal::exists(dir) {
            return Err("uninstalled, but the taskbar is not restored yet; data kept".into());
        }
        std::fs::remove_dir_all(dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))?;
        Ok("uninstalled, data removed".into())
    })())
}
