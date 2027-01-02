//! Scanners behind the app catalog and the file index. Everything here reads the machine;
//! the rules that decide what ends up in the catalog live in `echo_core::catalog`.

mod apps_folder;
pub mod files;
mod ides;
pub(crate) mod registry;
mod shortcuts;
mod steam;
pub(crate) mod sys;

use std::path::{Path, PathBuf};
use std::time::Instant;

use echo_core::catalog::{self, CatalogEntry, RawScan, Source};

pub use sys::expand_env;

/// The user's Documents folder (it may be redirected to OneDrive).
pub fn documents_dir() -> Option<std::path::PathBuf> {
    sys::known_folder(&windows::Win32::UI::Shell::FOLDERID_Documents)
}

#[derive(Clone, Debug)]
pub struct ScanOptions {
    /// Folders searched for projects (git roots), 3 levels deep.
    pub project_roots: Vec<PathBuf>,
    /// Also list programs that exist only under `Uninstall`.
    pub uninstall_entries: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        let mut roots = vec![PathBuf::from(r"D:\dev")];
        if let Some(h) = sys::env_path("USERPROFILE") {
            for d in [r"source\repos", "dev", "projects", "code", "src", "repos"] {
                roots.push(h.join(d));
            }
        }
        roots.retain(|r| r.is_dir());
        Self { project_roots: roots, uninstall_entries: false }
    }
}

#[derive(Clone, Debug)]
pub struct SourceReport {
    pub source: Source,
    pub count: usize,
    pub millis: f64,
}

pub const ALL_SOURCES: [Source; 7] = [
    Source::Shortcuts,
    Source::Programs,
    Source::AppsFolder,
    Source::Registry,
    Source::Steam,
    Source::Ides,
    Source::Projects,
];

/// Scan the listed sources concurrently. The returned `RawScan` only has those sources filled.
pub fn scan_sources(opts: &ScanOptions, which: &[Source]) -> (RawScan, Vec<SourceReport>) {
    let mut raw = RawScan::default();
    let mut reports = Vec::new();
    std::thread::scope(|s| {
        let handles: Vec<_> = which
            .iter()
            .map(|&src| {
                s.spawn(move || {
                    let t = Instant::now();
                    let mut part = RawScan::default();
                    match src {
                        Source::Shortcuts => part.shortcuts = shortcuts::shortcuts(),
                        Source::Programs => part.programs = shortcuts::programs(),
                        Source::AppsFolder => part.apps_folder = apps_folder::apps_folder(),
                        Source::Registry => {
                            part.app_paths = registry::app_paths();
                            if opts.uninstall_entries {
                                part.uninstall = registry::uninstall_entries();
                            }
                        }
                        Source::Steam => (part.steam_exe, part.steam_games) = steam::steam(),
                        Source::Ides => (part.ides, part.ides_late) = ides::ides(),
                        Source::Projects => part.projects = ides::projects(&opts.project_roots),
                    }
                    let count = match src {
                        Source::Shortcuts => part.shortcuts.len(),
                        Source::Programs => part.programs.len(),
                        Source::AppsFolder => part.apps_folder.len(),
                        Source::Registry => part.app_paths.len() + part.uninstall.len(),
                        Source::Steam => part.steam_games.len() + usize::from(part.steam_exe.is_some()),
                        Source::Ides => part.ides.len() + part.ides_late.len(),
                        Source::Projects => part.projects.len(),
                    };
                    (src, part, SourceReport { source: src, count, millis: t.elapsed().as_secs_f64() * 1000.0 })
                })
            })
            .collect();
        for h in handles {
            if let Ok((src, part, rep)) = h.join() {
                raw.update_from(part, &[src]);
                reports.push(rep);
            }
        }
    });
    (raw, reports)
}

/// A catalog that can refresh single sources (e.g. only Steam after a game install).
pub struct CatalogScanner {
    pub opts: ScanOptions,
    raw: RawScan,
}

impl CatalogScanner {
    pub fn new(opts: ScanOptions) -> Self {
        Self { opts, raw: RawScan::default() }
    }

    /// Rescan `which` and keep the rest from earlier scans.
    pub fn rescan(&mut self, which: &[Source]) -> Vec<SourceReport> {
        let (fresh, reports) = scan_sources(&self.opts, which);
        self.raw.update_from(fresh, which);
        reports
    }

    pub fn raw(&self) -> &RawScan {
        &self.raw
    }

    pub fn entries(&self) -> Vec<CatalogEntry> {
        catalog::merge(&self.raw, &|p| Path::new(p).is_file())
    }
}

pub fn installed_ides() -> Vec<echo_core::catalog::IdeFound> {
    let (early, late) = ides::ides();
    let mut out: Vec<echo_core::catalog::IdeFound> = Vec::new();
    for ide in early.into_iter().chain(late) {
        if !out.iter().any(|x| x.slug.eq_ignore_ascii_case(&ide.slug)) {
            out.push(ide);
        }
    }
    out
}
