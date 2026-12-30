//! Keeps the whitelist in step with the user's `commands.yaml`, as the old Echo's watcher did.

use std::time::Duration;

use echo_core::{
    commands::user::{self, Reload, Store},
    i18n::tr,
};
use echo_platform::{dirwatch, info, notify, quiet, warn};

/// The old watcher's debounce.
const SETTLE: Duration = Duration::from_millis(200);

/// Reads the file now and again when it changes, for as long as the result is kept. Without its
/// folder there is nothing to watch.
pub fn start() -> Option<dirwatch::DirWatch> {
    // A test never reads the owner's file.
    if quiet::in_test() {
        return None;
    }
    let path = user::file_path(std::env::var_os("ECHO_HOME").as_deref(), std::env::var_os("APPDATA").as_deref())?;
    let dir = path.parent()?.to_path_buf();
    let mut store = Store::new(path);
    apply(&mut store);
    if !dir.is_dir() {
        return None;
    }
    dirwatch::watch(&dir, SETTLE, move || apply(&mut store)).map_err(|e| warn!("commands watcher: {e}")).ok()
}

fn apply(store: &mut Store) {
    match store.reload() {
        Reload::Unchanged => {}
        Reload::Loaded { refused } => {
            user::publish(store.config());
            info!("commands read from {}", store.path().display());
            if !refused.is_empty() {
                report(&refused.join("\n"));
            }
        }
        Reload::Broken(why) => report(&why),
    }
}

fn report(why: &str) {
    warn!("commands.yaml: {why}");
    if notify::is_registered() {
        let title = tr("commands.yaml has a problem; the previous commands stay");
        let _ = notify::show(title, why, || {});
    }
}
