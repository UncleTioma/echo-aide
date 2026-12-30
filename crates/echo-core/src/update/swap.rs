use super::types::UpdateError;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TEMP_PREFIX_NEW: &str = "echo-aide_update_";
pub const TEMP_PREFIX_LEGACY: &str = "echo_assistant_update_";

pub fn is_update_temp(name: &str) -> bool {
    (name.starts_with(TEMP_PREFIX_NEW) || name.starts_with(TEMP_PREFIX_LEGACY)) && name.ends_with(".tmp")
}

pub fn make_temp_filename(version: &str, unique: u128) -> String {
    let safe_version: String = version
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    format!("{TEMP_PREFIX_NEW}v{safe_version}_{unique}.tmp")
}

pub fn move_or_copy_file(src: &Path, dst: &Path) -> Result<(), UpdateError> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }

    let mut input = File::open(src).map_err(|e| UpdateError::Io(format!("open source failed: {e}")))?;
    let mut output = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dst)
        .map_err(|e| UpdateError::Io(format!("create destination failed: {e}")))?;

    io::copy(&mut input, &mut output).map_err(|e| UpdateError::Io(format!("copy content failed: {e}")))?;
    output.sync_all().map_err(|e| UpdateError::Io(format!("sync destination failed: {e}")))?;
    drop(input);
    drop(output);
    let _ = fs::remove_file(src);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapOutcome {
    pub target_exe: PathBuf,
    pub backup_exe: PathBuf,
}

pub fn swap_executable(
    target_exe: &Path,
    new_exe: &Path,
    backup_exe: Option<&Path>,
) -> Result<SwapOutcome, UpdateError> {
    swap_with(target_exe, new_exe, backup_exe, move_or_copy_file)
}

fn swap_with<F>(
    target_exe: &Path,
    new_exe: &Path,
    backup_exe: Option<&Path>,
    move_fn: F,
) -> Result<SwapOutcome, UpdateError>
where
    F: FnOnce(&Path, &Path) -> Result<(), UpdateError>,
{
    let meta = fs::metadata(new_exe)
        .map_err(|e| UpdateError::NotFound(format!("update file not found at {}: {e}", new_exe.display())))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(UpdateError::Io(format!("update file is missing or empty: {}", new_exe.display())));
    }

    let backup = match backup_exe {
        Some(path) => {
            let _ = fs::remove_file(path);
            path.to_path_buf()
        }
        None => choose_backup_path(target_exe),
    };

    if target_exe.exists() {
        fs::rename(target_exe, &backup)
            .map_err(|e| UpdateError::Io(format!("failed to move current executable to {}: {e}", backup.display())))?;
    }

    if let Err(err) = move_fn(new_exe, target_exe) {
        let rolled_back = if backup.exists() { fs::rename(&backup, target_exe).is_ok() } else { true };
        return Err(UpdateError::SwapFailed { reason: err.to_string(), rolled_back });
    }

    Ok(SwapOutcome { target_exe: target_exe.to_path_buf(), backup_exe: backup })
}

fn choose_backup_path(target_exe: &Path) -> PathBuf {
    let default_old = PathBuf::from(format!("{}.old", target_exe.display()));
    if !default_old.exists() || fs::remove_file(&default_old).is_ok() {
        return default_old;
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    PathBuf::from(format!("{}.{nanos}.old", target_exe.display()))
}

pub fn rollback_executable(target_exe: &Path, backup_exe: &Path) -> Result<(), UpdateError> {
    if !backup_exe.exists() {
        return Err(UpdateError::NotFound(format!("backup executable not found: {}", backup_exe.display())));
    }
    if target_exe.exists() && fs::remove_file(target_exe).is_err() {
        let failed = PathBuf::from(format!("{}.failed", target_exe.display()));
        let _ = fs::remove_file(&failed);
        fs::rename(target_exe, &failed)
            .map_err(|e| UpdateError::Io(format!("failed to move broken executable aside: {e}")))?;
    }
    fs::rename(backup_exe, target_exe)
        .map_err(|e| UpdateError::Io(format!("failed to restore backup executable: {e}")))?;
    Ok(())
}

pub fn cleanup_old_executables_in(exe_dir: Option<&Path>, temp_dir: Option<&Path>) -> usize {
    let mut removed = 0;
    if let Some(dir) = exe_dir {
        removed += clean_dir(dir, true);
    }
    if let Some(dir) = temp_dir {
        if exe_dir != Some(dir) {
            removed += clean_dir(dir, false);
        }
    }
    removed
}

fn clean_dir(dir: &Path, remove_old_backups: bool) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let should_remove = is_update_temp(&name) || (remove_old_backups && name.ends_with(".old"));
        if should_remove && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("echo-update-swap-{label}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn move_or_copy_file_moves_and_removes_source() {
        let src_dir = TempDir::new("src");
        let dst_dir = TempDir::new("dst");
        let src_file = src_dir.path().join("test_src.bin");
        let dst_file = dst_dir.path().join("test_dst.bin");
        let content = b"cross volume move or copy test data";

        fs::write(&src_file, content).unwrap();
        move_or_copy_file(&src_file, &dst_file).unwrap();

        assert!(!src_file.exists(), "expected src file to be deleted after move_or_copy");
        assert_eq!(fs::read(&dst_file).unwrap(), content);
    }

    #[test]
    fn cleanup_old_executables() {
        let dir = TempDir::new("cleanup");
        let test_file = dir.path().join("echo_assistant_update_v99.99.99_99999.tmp");
        fs::write(&test_file, b"test").unwrap();

        cleanup_old_executables_in(None, Some(dir.path()));
        assert!(!test_file.exists(), "expected temp update file to be deleted");
    }

    #[test]
    fn cleanup_legacy_and_new_temp_files_and_old_backups() {
        let exe_dir = TempDir::new("exe");
        let temp_dir = TempDir::new("tmp");

        let legacy = temp_dir.path().join("echo_assistant_update_v0.30.0_12345.tmp");
        let modern = temp_dir.path().join("echo-aide_update_v0.31.0_12345.tmp");
        let unrelated = temp_dir.path().join("keep_me.tmp");
        let old_exe = exe_dir.path().join("EchoAide.exe.old");
        let current_exe = exe_dir.path().join("EchoAide.exe");

        fs::write(&legacy, b"legacy tmp").unwrap();
        fs::write(&modern, b"new tmp").unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        fs::write(&old_exe, b"old").unwrap();
        fs::write(&current_exe, b"current").unwrap();

        let removed = cleanup_old_executables_in(Some(exe_dir.path()), Some(temp_dir.path()));
        assert_eq!(removed, 3);
        assert!(!legacy.exists());
        assert!(!modern.exists());
        assert!(!old_exe.exists());
        assert!(unrelated.exists());
        assert!(current_exe.exists());
    }

    #[test]
    fn swap_and_rollback_in_temp_dir() {
        let dir = TempDir::new("swap");
        let target = dir.path().join("EchoAide.exe");
        let new_exe = dir.path().join("echo-aide_update_v0.51.0_1.tmp");

        fs::write(&target, b"old binary v0.50.0").unwrap();
        fs::write(&new_exe, b"new binary v0.51.0").unwrap();

        let outcome = swap_executable(&target, &new_exe, None).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new binary v0.51.0");
        assert_eq!(fs::read(&outcome.backup_exe).unwrap(), b"old binary v0.50.0");
        assert!(!new_exe.exists());

        rollback_executable(&target, &outcome.backup_exe).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"old binary v0.50.0");
        assert!(!outcome.backup_exe.exists());
    }

    #[test]
    fn swap_rolls_back_automatically_when_move_fails() {
        let dir = TempDir::new("rollback");
        let target = dir.path().join("EchoAide.exe");
        let new_exe = dir.path().join("echo.new.exe");

        fs::write(&target, b"original exe").unwrap();
        fs::write(&new_exe, b"replacement exe").unwrap();

        let err = swap_with(&target, &new_exe, None, |_, _| Err(UpdateError::Io("disk full".into()))).unwrap_err();
        assert!(matches!(err, UpdateError::SwapFailed { rolled_back: true, .. }));
        assert_eq!(fs::read(&target).unwrap(), b"original exe");
        assert!(new_exe.exists());
    }
}
