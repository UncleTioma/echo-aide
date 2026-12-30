//! Runs the one-time import of the old Echo's data before the app reads its settings.

use echo_core::clip::intro;
use echo_core::old_data;
use echo_core::settings::import::ImportContext;
use echo_core::settings_store::SETTINGS_FILE;
use echo_platform::credentials::CredentialManagerStore;
use echo_platform::{info, warn};
use std::path::Path;

/// `--try` copies the data but never touches the credential store.
pub fn run(dir: &Path, try_mode: bool) {
    let old = old_data::old_dir(std::env::var_os("APPDATA").as_deref());
    if let Some(old) = &old {
        import(old, dir, try_mode);
    }
    // Without a file here an import that failed is tried again at the next start.
    if old.is_none() || dir.join(SETTINGS_FILE).exists() {
        if let Err(e) = intro::settle(dir) {
            warn!("clipboard history: {e}");
        }
    }
}

fn import(old: &Path, dir: &Path, try_mode: bool) {
    let mut store = CredentialManagerStore;
    let report = old_data::import_old(old, dir, ImportContext::default(), (!try_mode).then_some(&mut store));
    if report != old_data::Report::default() {
        info!("old Echo import: {report:?}");
    }
    for problem in &report.problems {
        warn!("old Echo import: {problem}");
    }
}
