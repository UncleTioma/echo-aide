//! Scan rules shared with the Go index: which directories are skipped, depth, timing.

use std::time::Duration;

/// Same depth cap as the Go live search.
pub const MAX_DEPTH: u32 = 10;
/// Results per query.
pub const QUERY_LIMIT: usize = 200;
/// A cache younger than this is used as is and not rescanned.
pub const CACHE_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// A stale cache waits this long before the first background rescan (do not compete with startup).
pub const STARTUP_DELAY: Duration = Duration::from_secs(60);
/// No search for this long: the snapshot is dropped.
pub const IDLE_UNLOAD: Duration = Duration::from_secs(10 * 60);

/// Directory names never entered or indexed (Go `isIgnoredDir`).
pub fn is_ignored_dir(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        "$recycle.bin"
            | "system volume information"
            | "recovery"
            | "$winreagent"
            | ".git"
            | ".svn"
            | ".hg"
            | "node_modules"
            | "vendor"
            | ".venv"
            | "env"
            | "venv"
            | "appdata"
            | ".cache"
            | ".npm"
            | ".cargo"
            | ".rustup"
            | ".nuget"
            | "target"
            | "bin"
            | "obj"
            | "dist"
            | "build"
            | ".next"
            | ".nuxt"
            | ".idea"
            | ".vscode"
            | "windows"
            | "program files"
            | "program files (x86)"
            | "programdata"
    )
}

/// `path` equals an exclusion or lies below it (case-insensitive, either separator).
pub fn is_path_excluded(path: &str, exclusions: &[String]) -> bool {
    let norm = |s: &str| s.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let p = norm(path);
    exclusions.iter().filter(|e| !e.trim().is_empty()).any(|e| {
        let e = norm(e);
        p == e || p.starts_with(&format!("{e}\\"))
    })
}

/// How long to wait before the next background scan: nothing to do while the cache is fresh,
/// a short grace period when it is stale, immediately when there was no cache.
pub fn scan_delay(now_secs: u64, scanned_at: u64, cached: bool) -> Duration {
    if !cached {
        return Duration::ZERO;
    }
    let age = Duration::from_secs(now_secs.saturating_sub(scanned_at));
    if age < CACHE_INTERVAL {
        CACHE_INTERVAL - age
    } else {
        STARTUP_DELAY
    }
}
