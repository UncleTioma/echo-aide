use std::path::{Path, PathBuf};

use echo_core::i18n::tr;

pub const DOWNLOAD_URL: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

const DLLS: [&str; 3] = ["MSVCP140.dll", "VCRUNTIME140.dll", "VCRUNTIME140_1.dll"];

pub fn message() -> &'static str {
    tr("The Microsoft Visual C++ library is missing. Get it in Settings > Voice")
}

pub fn missing() -> bool {
    let Some(sys) = system_dir() else {
        return false;
    };
    missing_in(None, &sys)
}

pub fn missing_for(program: &Path) -> bool {
    let Some(sys) = system_dir() else {
        return false;
    };
    missing_in(program_dir(program), &sys)
}

fn program_dir(program: &Path) -> Option<&Path> {
    program.parent().filter(|p| !p.as_os_str().is_empty())
}

fn missing_in(app_dir: Option<&Path>, system_dir: &Path) -> bool {
    DLLS.iter().any(|dll| !system_dir.join(dll).is_file() && !app_dir.is_some_and(|dir| dir.join(dll).is_file()))
}

#[cfg(windows)]
fn system_dir() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a writable UTF-16 slice whose length fits in `u32`.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 {
        return None;
    }
    let slice = if n < buf.len() {
        buf[..n].to_vec()
    } else {
        let mut bigger = vec![0u16; n];
        // SAFETY: `bigger` is allocated to the buffer size reported by `GetSystemDirectoryW`.
        let m = unsafe { GetSystemDirectoryW(Some(&mut bigger)) } as usize;
        if m == 0 || m >= bigger.len() {
            return None;
        }
        bigger[..m].to_vec()
    };
    Some(PathBuf::from(OsString::from_wide(&slice)))
}

#[cfg(not(windows))]
fn system_dir() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-vc-runtime-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_in_checks_app_and_system_folders() {
        let root = temp_root("folders");
        let sys = root.join("system32");
        let app = root.join("app");
        fs::create_dir_all(&sys).unwrap();
        fs::create_dir_all(&app).unwrap();

        assert!(missing_in(None, &sys));
        assert!(missing_in(Some(&app), &sys));

        fs::write(sys.join("MSVCP140.dll"), b"").unwrap();
        fs::write(sys.join("VCRUNTIME140.dll"), b"").unwrap();
        assert!(missing_in(None, &sys));
        assert!(missing_in(Some(&app), &sys));

        fs::write(app.join("VCRUNTIME140_1.dll"), b"").unwrap();
        assert!(missing_in(None, &sys));
        assert!(!missing_in(Some(&app), &sys));

        fs::write(sys.join("VCRUNTIME140_1.dll"), b"").unwrap();
        assert!(!missing_in(None, &sys));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bare_program_name_checks_only_system_folder() {
        assert_eq!(program_dir(Path::new("whisper-cli.exe")), None);
        assert_eq!(program_dir(Path::new("")), None);
        assert_eq!(program_dir(Path::new(r"C:\echo\whisper-cli.exe")), Some(Path::new(r"C:\echo")));
    }

    #[cfg(windows)]
    #[test]
    fn system_dir_is_readable() {
        assert!(system_dir().is_some_and(|p| p.is_dir()));
    }
}
