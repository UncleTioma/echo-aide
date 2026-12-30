#![windows_subsystem = "windows"]

mod app;
mod cli;
mod setup;
mod shell;
mod taskbar_control;

use cli::{Command, Route};
use echo_core::paths;
use echo_core::taskbar_state;
use echo_core::update::flow::WATCH_FOR;
use echo_platform::taskbar::{self, guard};
use echo_platform::{claude_status, console, info, instance, log, msgwin, warn};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};
use taskbar_control::TaskbarControl;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Tag of our `WM_COPYDATA` messages ("ECO1"); anything else is ignored.
const WIRE_TAG: usize = 0x4543_4F31;

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match cli::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            console::print(&format!("echo: {e}\n{}", cli::USAGE), true);
            return 2;
        }
    };
    if let Command::Render { view, out, options } = &cmd {
        return match shell::render::run(view, Path::new(out), options) {
            Ok(()) => 0,
            Err(e) => {
                console::print(&format!("echo: render: {e}\n"), true);
                1
            }
        };
    }
    match cmd {
        Command::Version => {
            console::print(&format!("Echo {VERSION}\n"), false);
            return 0;
        }
        Command::Help => {
            console::print(cli::USAGE, false);
            return 0;
        }
        _ => {}
    }

    let data_dir = paths::data_dir_from_env();
    // Guard roles run without logger, instance check or console: they must stay tiny.
    match (&cmd, &data_dir) {
        (Command::SpawnGuard(pid), Some(dir)) => return guard::run_spawn_guard(*pid, dir),
        (Command::Guard { pid, dir }, _) => return guard::run_guard(*pid, Path::new(dir)),
        // Claude Code waits for its status line and shows what it prints: no log, no message.
        (Command::ClaudeStatus { dir: Some(dir) }, _) => return claude_status::run(Path::new(dir)),
        (Command::ClaudeStatus { dir: None }, Some(dir)) => return claude_status::run(dir),
        (Command::ClaudeStatus { dir: None }, None) => return 0,
        _ => {}
    }

    let Some(dir) = data_dir else {
        console::print("echo: cannot find the data folder (set ECHO_HOME)\n", true);
        return 1;
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        console::print(&format!("echo: cannot create {}: {e}\n", dir.display()), true);
        return 1;
    }

    if cmd == Command::Restore {
        let (ok, text) = match taskbar::coexist::restore_after_old() {
            Ok(_) => guard::restore_now(&dir),
            Err(e) => (false, e),
        };
        console::print(&format!("echo: {text}\n"), !ok);
        return i32::from(!ok);
    }

    match &cmd {
        Command::Install => return setup::install(&dir, forward),
        Command::Uninstall { purge } => return setup::uninstall(&dir, *purge, forward),
        Command::Handover { pid, target } => {
            let class = window_class(&paths::instance_key(&dir));
            return match echo_platform::update::handover(*pid, Path::new(target), &class, &dir, WATCH_FOR) {
                Ok(_) => 0,
                Err(e) => {
                    console::print(&format!("echo: update: {e}\n"), true);
                    1
                }
            };
        }
        _ => {}
    }

    // `--try` copies live beside the normal one, so they get their own key.
    let normal_key = paths::instance_key(&dir);
    let try_key = format!("{normal_key}{}", cli::TRY_SUFFIX);
    match cli::route(&cmd, instance::exists(&normal_key), instance::exists(&try_key)) {
        Route::Exit => return 0,
        Route::Forward { normal, trial } => {
            let mut code = 0;
            if normal {
                code = forward(&cmd, &normal_key);
            }
            if trial {
                code = code.max(forward(&cmd, &try_key));
            }
            return code;
        }
        Route::Start => {}
    }
    if cmd == Command::Activate && setup::adopt(&dir) {
        return 0;
    }
    let key = if cmd == Command::Try { try_key } else { normal_key };

    // Another start may have won the race since the probe above.
    match instance::acquire(&key) {
        Ok(instance::Acquired::Existing) => forward(&cmd, &key),
        Ok(instance::Acquired::First(guard)) => {
            let code = first_copy(cmd, &dir, &key);
            // The next copy must find neither the lock nor a taskbar in our hands.
            drop(guard);
            setup::start_next();
            code
        }
        Err(e) => {
            console::print(&format!("echo: single-instance check failed: {e}\n"), true);
            1
        }
    }
}

pub(crate) fn init_logging(dir: &Path) {
    echo_platform::crash::install(paths::crash_path(dir), VERSION);
    if let Err(e) = log::init(paths::log_path(dir), paths::log_old_path(dir), log::Level::Info) {
        console::print(&format!("echo: cannot open log file: {e}\n"), true);
    }
}

/// Second copy: hand the command to the first one and leave.
fn forward(cmd: &Command, key: &str) -> i32 {
    let wire = cmd.to_wire().unwrap_or_else(|| "activate".into());
    let class = window_class(key);
    // The first copy may still be creating its window.
    for _ in 0..60 {
        if let Some(hwnd) = msgwin::find(&class) {
            // This process has the user's focus right; the running copy needs it to show a window.
            msgwin::allow_foreground(hwnd);
            return if msgwin::send(hwnd, WIRE_TAG, wire.as_bytes(), 3000) {
                0
            } else {
                console::print("echo: the running copy did not answer\n", true);
                1
            };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    console::print("echo: the running copy has no command window\n", true);
    1
}

fn first_copy(cmd: Command, dir: &Path, key: &str) -> i32 {
    let started = Instant::now();
    init_logging(dir);
    info!("echo {VERSION} starting pid={} data_dir={}", std::process::id(), dir.display());
    // `--try` never touches the taskbar: no recovery, no hiding, no guard.
    let taskbar = (cmd != Command::Try).then(|| {
        taskbar_recover(dir);
        Rc::new(RefCell::new(TaskbarControl::new(dir)))
    });

    let window = msgwin::MessageWindow::create(
        &window_class(key),
        Box::new(|tag, bytes| {
            if tag != WIRE_TAG {
                return;
            }
            match std::str::from_utf8(bytes).ok().and_then(Command::from_wire) {
                Some(c) => handle(&c, "received"),
                None => warn!("ignored a malformed command ({} bytes)", bytes.len()),
            }
        }),
    );
    let _window = match window {
        Ok(w) => w,
        Err(e) => {
            echo_platform::error!("cannot create the command window: {e}");
            return 1;
        }
    };
    info!("ready in {} ms", started.elapsed().as_millis());
    if cmd != Command::Activate {
        handle(&cmd, "initial");
    }
    // Follows the "Mode" setting: at start and each time the settings change.
    let control = taskbar.clone();
    let code = app::run(
        dir,
        cmd == Command::Try,
        Box::new(move |mode: &str| {
            if let Some(tb) = &control {
                tb.borrow_mut().apply(mode);
            }
        }),
    );
    info!("exiting with code {code}");
    if let Some(tb) = taskbar {
        tb.borrow_mut().finish();
    }
    if code == 0 {
        let _ = std::fs::write(dir.join(taskbar_state::CLEAN_EXIT_FILE), b"clean\n");
    }
    code
}

/// Recovers a taskbar left hidden by a dead copy: both it and its guard died earlier, and the
/// journal is the only memory of the real taskbar.
fn taskbar_recover(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(taskbar_state::CLEAN_EXIT_FILE));
    if taskbar::dry_run() {
        info!("taskbar: DRY RUN, Explorer is not touched");
    }
    match taskbar::coexist::restore_after_old() {
        Ok(false) => {}
        Ok(true) => info!("taskbar: restored after the old Echo"),
        Err(e) => warn!("taskbar: cannot restore after the old Echo: {e}"),
    }
    match taskbar::restore_from_journal(dir, taskbar::api_from_env().as_ref()) {
        Ok(taskbar::Restored::NothingToDo) => {}
        Ok(r) => info!("taskbar: restored from a leftover journal ({r:?})"),
        Err(e) => warn!("taskbar: cannot restore from a leftover journal: {e}"),
    }
    if echo_platform::notifications::journal_exists(dir) {
        match echo_platform::notifications::restore_from_journal(dir) {
            Ok(n) => info!("notifications: restored {n} banner setting(s) from leftover journal"),
            Err(e) => warn!("notifications: cannot restore leftover banner settings: {e}"),
        }
    }
}

/// Applies a command in the running copy; UI changes are queued for the main loop.
fn handle(cmd: &Command, origin: &str) {
    info!("{origin} command: {cmd:?}");
    if *cmd == Command::Quit {
        msgwin::request_quit(0);
    } else if *cmd == Command::ToggleInput {
        echo_platform::uiloop::post(echo_platform::uiloop::Event::PillInputToggle);
    } else if let Some(which) = dialog_of(cmd) {
        echo_platform::uiloop::post(echo_platform::uiloop::Event::OpenDialog(which));
    } else if *cmd == Command::Activate || matches!(cmd, Command::Show(s) if s == "spotlight") {
        echo_platform::uiloop::post(echo_platform::uiloop::Event::SpotlightToggle(Instant::now()));
    } else if matches!(cmd, Command::Show(s) if s == "chat") {
        echo_platform::uiloop::post(echo_platform::uiloop::Event::ChatShow { anchor: None, toggle: false });
    }
}

fn dialog_of(cmd: &Command) -> Option<echo_platform::uiloop::Dialog> {
    use echo_platform::uiloop::Dialog;
    match cmd {
        Command::Show(what) if what == "settings" => Some(Dialog::Settings),
        Command::Show(what) if what == "wizard" => Some(Dialog::Wizard),
        Command::Show(what) if what == "recordings" => Some(Dialog::Recordings),
        _ => None,
    }
}

fn window_class(key: &str) -> String {
    format!("Echo.Msg.{key}")
}

#[cfg(test)]
mod tests {
    /// `echo_platform` is built without `cfg(test)` here: launches stay off only if it knows the exe path.
    #[test]
    fn echo_platform_sees_a_test_binary() {
        assert!(echo_platform::quiet::in_test(), "{:?}", std::env::current_exe());
    }
}
