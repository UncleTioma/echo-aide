//! "Do nothing on the user's desktop": `ECHO_TEST` runs and test binaries never open programs,
//! touch other windows or change the system.

use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

/// Whether this process is a cargo test binary, told by its path (see [`is_test_exe`]). That also
/// covers this crate linked into another crate's tests, where `cfg!(test)` is off.
pub fn in_test() -> bool {
    static IN_TEST: OnceLock<bool> = OnceLock::new();
    *IN_TEST.get_or_init(|| cfg!(test) || std::env::current_exe().is_ok_and(|exe| is_test_exe(&exe)))
}

/// Whether desktop side effects are switched off: [`in_test`] or `ECHO_TEST`.
pub fn quiet() -> bool {
    static QUIET: OnceLock<bool> = OnceLock::new();
    *QUIET.get_or_init(|| std::env::var_os("ECHO_TEST").is_some() || in_test())
}

/// Cargo names a test binary `<name>-<16 hex>.exe` and puts it in `target/<profile>/deps`, or, in
/// newer layouts, in `target/<profile>/build/<package>/<hash>/out`. The shipped exe has no hash in
/// its name, so no folder it is installed in can match.
fn is_test_exe(exe: &Path) -> bool {
    let hex = |s: &str| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit());
    fn name(dir: Option<&Path>) -> Option<&str> {
        dir.and_then(Path::file_name).and_then(|n| n.to_str())
    }
    let hashed = exe.file_stem().and_then(|s| s.to_str()).and_then(|s| s.rsplit_once('-'));
    if !hashed.is_some_and(|(_, hash)| hex(hash)) {
        return false;
    }
    let parent = exe.parent();
    let unit = parent.and_then(Path::parent);
    match name(parent) {
        Some("deps") => true,
        Some("out") => {
            name(unit).is_some_and(hex) && name(unit.and_then(Path::parent).and_then(Path::parent)) == Some("build")
        }
        _ => false,
    }
}

/// Records what a quiet process did not do: on stderr and, since cargo hides the output of passing
/// tests, in the file `ECHO_TEST_LAUNCH_LOG` names.
pub fn blocked(verb: &str, target: &str, args: &str) {
    let exe = std::env::current_exe().ok();
    let exe = exe.as_deref().and_then(Path::file_stem).map(|s| s.to_string_lossy()).unwrap_or_default();
    let thread = std::thread::current();
    let line = format!(
        "ECHO_TEST blocked launch: {verb} {target} {args} [exe={exe} thread={}]\n",
        thread.name().unwrap_or("?")
    );
    eprint!("{line}");
    if let Some(path) = std::env::var_os("ECHO_TEST_LAUNCH_LOG") {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cargo_test_binaries_match() {
        for exe in [
            r"C:\ws\target\debug\deps\echo_app-0a1b2c3d4e5f6a7b.exe",
            r"C:\ws\target-check\debug\build\echo-app\86623d8aff35fc1e\out\echo_aide-86623d8aff35fc1e.exe",
        ] {
            assert!(is_test_exe(Path::new(exe)), "{exe}");
        }
        for exe in [
            r"C:\ws\target\release\echo-aide.exe",
            r"C:\ws\target\debug\echo-aide.exe",
            r"C:\Apps\deps\echo-aide.exe",
            r"C:\Apps\out\echo-aide.exe",
            r"C:\ws\target\debug\build\echo-app\86623d8aff35fc1e\out\echo-aide.exe",
            r"C:\Apps\out\echo_aide-86623d8aff35fc1e.exe",
            "echo-aide.exe",
        ] {
            assert!(!is_test_exe(Path::new(exe)), "{exe}");
        }
        assert!(in_test() && quiet());
    }
}
