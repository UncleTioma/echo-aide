//! Application catalog: the pure part of "what can Start launch".
//!
//! Scanners (in `echo-platform`) hand over a [`RawScan`]; [`merge`] applies the same
//! ignore/dedupe rules as the old Go scanner (first source wins, targets are deduplicated)
//! and returns plain [`CatalogEntry`] values for the resolver.

mod ide;
mod lnk;
mod project;
mod steam;

use std::collections::{BTreeMap, HashMap};

pub use ide::{canonical_ide_info, is_editor_slug, jetbrains_recent_projects, vscode_recent_folders, IdeFound};
pub use lnk::{parse_lnk, parse_lnk_with, LnkInfo};
pub use project::{detect_project_type, is_ignored_project_dir, scan_project_roots, ProjectInfo};
pub use steam::{parse_app_manifest, parse_library_folders};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CatalogKind {
    StartMenu,
    Programs,
    AppsFolder,
    Registry,
    Uninstall,
    Steam,
    Ide,
    Project,
}

impl CatalogKind {
    /// Same labels the Go catalog used in `Source`.
    pub fn label(self) -> &'static str {
        match self {
            Self::StartMenu => "start_menu",
            Self::Programs => "programs",
            Self::AppsFolder => "apps_folder",
            Self::Registry => "registry",
            Self::Uninstall => "uninstall",
            Self::Steam => "steam",
            Self::Ide => "ide",
            Self::Project => "project",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// A plain executable.
    Exe { path: String },
    /// A `.lnk`/`.url` file; `target` is the resolved exe when known.
    Shortcut { path: String, target: Option<String> },
    /// Packaged app: `shell:AppsFolder\<app_id>`.
    AppsFolder { app_id: String },
    /// `steam://rungameid/..` and similar.
    Url { url: String },
    /// A project folder, opened in an IDE chosen by the caller.
    Project { path: String, project_type: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Slug of the display name (unique per catalog; projects use `project:<path>`).
    pub id: String,
    pub name: String,
    pub kind: CatalogKind,
    pub launch: Launch,
    /// Where an icon can be read from (exe, `.lnk`, or a shell path).
    pub icon_source: Option<String>,
    pub keywords: Vec<String>,
    pub aliases: Vec<String>,
}

/// Lowercase, strip brackets/quotes/`&`/`...`, join words with `-` (Go `slugify`).
pub fn slugify(s: &str) -> String {
    let lower = s.trim().to_lowercase();
    let mut cleaned = String::with_capacity(lower.len());
    let mut rest = lower.as_str();
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("...") {
            rest = &rest[3..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        if matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '\'' | '"' | '&') {
            continue;
        }
        cleaned.push(c);
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join("-")
}

/// Last path component, either separator.
pub fn base_name(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

/// Extension with the dot, lowercase; empty when none.
pub fn ext_lower(p: &str) -> String {
    let b = base_name(p);
    match b.rfind('.') {
        Some(i) => b[i..].to_lowercase(),
        None => String::new(),
    }
}

fn is_technical_app_name(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() || t.contains(' ') {
        return false;
    }
    if t.matches('.').count() >= 2 {
        return true;
    }
    if t.find('.') == Some(8) && t.as_bytes()[..8].iter().all(u8::is_ascii_hexdigit) {
        return true;
    }
    false
}

const IGNORED_WORDS: &[&str] = &[
    "uninstall",
    "uninst",
    "help",
    "documentation",
    "readme",
    "manual",
    "license",
    "release notes",
    "data collection",
    "setup",
    "installer",
    "update",
    "updater",
    "autostarter",
    "crashpad",
    "elevator",
    "fsnotifier",
    "restarter",
    "repair",
    "askpass",
    "native-host",
    "native host",
    "toast",
    "ssh-proxy",
    "make-data-folder",
    "mcphost",
    "mcp host",
    "command-runner",
    "remote-dev",
    "winpty-agent",
    "webhelper",
    "helper",
    "elevatedft",
    "packaging",
    "add to archive",
];

/// Helpers, installers and technical ids that must not show up as apps.
pub fn is_ignored_app(name: &str) -> bool {
    if is_technical_app_name(name) {
        return true;
    }
    let lower = name.to_lowercase();
    IGNORED_WORDS.iter().any(|w| lower.contains(w))
}

const IGNORED_EXE_EXACT: &[&str] = &[
    "elevator.exe",
    "fsnotifier.exe",
    "fsnotifier64.exe",
    "fsnotifier-wsl.exe",
    "jetbrains_client.exe",
    "jetbrains_client64.exe",
    "remote-dev-server.exe",
    "winprocesslisthelper.exe",
    "restarter.exe",
    "repair.exe",
    "repair64.exe",
    "runner.exe",
    "ltedit.exe",
    "winpty-agent.exe",
    "launcher.exe",
    "installer.exe",
    "uninstall.exe",
    "unins000.exe",
    "helper.exe",
    "crashpad_handler.exe",
    "update.exe",
];

const IGNORED_EXE_PARTS: &[&str] = &[
    "uninstall",
    "unins000",
    "helper",
    "crashpad",
    "elevator",
    "fsnotifier",
    "restarter",
    "repair",
    "client64",
    "remote-dev",
];

/// Executable file names (not paths) that are never a user-facing app.
pub fn is_ignored_exe(base_exe: &str) -> bool {
    let b = base_exe.to_lowercase();
    IGNORED_EXE_EXACT.contains(&b.as_str()) || IGNORED_EXE_PARTS.iter().any(|s| b.contains(s))
}

/// First letters of a multi-word name (`Visual Studio Code` -> `vsc`), empty for one word.
pub fn app_acronym(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() < 2 {
        return String::new();
    }
    let acr: String = words
        .iter()
        .filter_map(|w| w.chars().find(char::is_ascii_alphanumeric))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if acr.chars().count() < 2 {
        String::new()
    } else {
        acr
    }
}

// ---- raw scan data -------------------------------------------------------------------------

/// A `.lnk`/`.url` found in Start menu or Desktop folders, in directory-walk order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShortcutRaw {
    pub path: String,
    /// Resolved target exe, only when it exists and ends with `.exe` (else Go keeps the shortcut).
    pub target: Option<String>,
    pub icon: Option<String>,
}

/// An exe in `%LOCALAPPDATA%\Programs` (depth 1 or 2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramRaw {
    pub file_name: String,
    pub path: String,
}

/// One `Uninstall` registry entry reduced to what the merger needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UninstallRaw {
    pub display_name: String,
    /// Existing exe taken from `DisplayIcon`/`InstallLocation`.
    pub exe: String,
}

/// Everything the scanners found, before any rule is applied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawScan {
    pub shortcuts: Vec<ShortcutRaw>,
    pub programs: Vec<ProgramRaw>,
    /// `(display name, AppUserModelID)`.
    pub apps_folder: Vec<(String, String)>,
    /// `(App Paths key name, default value)`.
    pub app_paths: Vec<(String, String)>,
    pub uninstall: Vec<UninstallRaw>,
    pub steam_exe: Option<String>,
    /// `(appid, name)`.
    pub steam_games: Vec<(String, String)>,
    /// IDE executables that exist on disk, see [`IdeFound`].
    pub ides: Vec<IdeFound>,
    /// IDEs found on `PATH` and Notepad: considered after the ones derived from other sources.
    pub ides_late: Vec<IdeFound>,
    pub projects: Vec<ProjectInfo>,
}

struct Merger {
    found: BTreeMap<String, CatalogEntry>,
    seen_targets: HashMap<String, String>,
}

fn entry(slug: &str, name: &str, kind: CatalogKind, launch: Launch, icon: Option<String>) -> CatalogEntry {
    let keywords = keywords_of(name);
    let acr = app_acronym(name);
    CatalogEntry {
        id: slug.to_string(),
        name: name.to_string(),
        kind,
        launch,
        icon_source: icon,
        keywords,
        aliases: if acr.is_empty() { Vec::new() } else { vec![acr] },
    }
}

fn keywords_of(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in name.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        if w.chars().count() >= 2 && !out.iter().any(|x| x == w) {
            out.push(w.to_string());
        }
    }
    out
}

fn lower_target(p: &str) -> String {
    p.to_lowercase()
}

impl Merger {
    fn new() -> Self {
        Self { found: BTreeMap::new(), seen_targets: HashMap::new() }
    }

    fn shortcut(&mut self, s: &ShortcutRaw) {
        let file = base_name(&s.path);
        let ext = ext_lower(&s.path);
        if ext != ".lnk" && ext != ".url" {
            return;
        }
        let stem = &file[..file.len() - ext.len()];
        if is_ignored_app(stem) {
            return;
        }
        let slug = slugify(stem);
        if slug.is_empty() || self.found.contains_key(&slug) {
            return;
        }
        let mut target = None;
        if ext == ".lnk" {
            if let Some(t) = &s.target {
                if is_ignored_exe(base_name(t)) {
                    return;
                }
                let norm = lower_target(t);
                if self.seen_targets.contains_key(&norm) {
                    return;
                }
                self.seen_targets.insert(norm.clone(), slug.clone());
                let exe_base = base_name(&norm).to_string();
                if !exe_base.is_empty() {
                    self.seen_targets.insert(exe_base, slug.clone());
                }
                target = Some(t.clone());
            }
        }
        let icon = s.icon.clone().or_else(|| target.clone()).or_else(|| Some(s.path.clone()));
        let launch = Launch::Shortcut { path: s.path.clone(), target };
        self.found.insert(slug.clone(), entry(&slug, stem, CatalogKind::StartMenu, launch, icon));
    }

    fn program(&mut self, p: &ProgramRaw) {
        if is_ignored_exe(&p.file_name) {
            return;
        }
        let stem = match p.file_name.rfind('.') {
            Some(i) => &p.file_name[..i],
            None => &p.file_name,
        };
        let slug = slugify(stem);
        if slug.is_empty() || is_ignored_app(&slug) {
            return;
        }
        let norm = lower_target(&p.path);
        let exe_base = p.file_name.to_lowercase();
        if self.found.contains_key(&slug)
            || self.seen_targets.contains_key(&norm)
            || self.seen_targets.contains_key(&exe_base)
        {
            return;
        }
        self.seen_targets.insert(norm, slug.clone());
        self.seen_targets.insert(exe_base, slug.clone());
        let launch = Launch::Exe { path: p.path.clone() };
        self.found.insert(slug.clone(), entry(&slug, stem, CatalogKind::Programs, launch, Some(p.path.clone())));
    }

    fn apps_folder(&mut self, name: &str, app_id: &str) {
        let (name, app_id) = (name.trim(), app_id.trim());
        if name.is_empty() || app_id.is_empty() || app_id.starts_with("Microsoft.AutoGenerated.") {
            return;
        }
        let lower_id = app_id.to_lowercase();
        if [".chm", ".url", ".msc"].iter().any(|e| lower_id.ends_with(e)) {
            return;
        }
        if is_ignored_app(name) || is_ignored_exe(base_name(app_id)) {
            return;
        }
        let slug = slugify(name);
        if slug.is_empty() || is_ignored_app(&slug) || self.found.contains_key(&slug) {
            return;
        }
        if lower_id.ends_with(".exe") {
            let exe_base = base_name(&lower_id).to_string();
            if self.seen_targets.contains_key(&exe_base) {
                return;
            }
            self.seen_targets.insert(exe_base, slug.clone());
        }
        let launch = Launch::AppsFolder { app_id: app_id.to_string() };
        let icon = Some(format!("shell:AppsFolder\\{app_id}"));
        self.found.insert(slug.clone(), entry(&slug, name, CatalogKind::AppsFolder, launch, icon));
    }

    fn app_path(&mut self, key: &str, value: &str) {
        if is_ignored_exe(key) || value.is_empty() {
            return;
        }
        let name = key.strip_suffix(".exe").unwrap_or(key);
        let slug = slugify(key.to_lowercase().strip_suffix(".exe").unwrap_or(&key.to_lowercase()));
        let norm = value.trim_matches(|c| c == '"' || c == ' ').to_lowercase();
        let exe_base = base_name(&norm).to_string();
        if slug.is_empty() || is_ignored_app(&slug) || self.found.contains_key(&slug) {
            return;
        }
        if self.seen_targets.contains_key(&norm) || self.seen_targets.contains_key(&exe_base) {
            return;
        }
        self.seen_targets.insert(norm, slug.clone());
        if !exe_base.is_empty() {
            self.seen_targets.insert(exe_base, slug.clone());
        }
        let path = value.trim_matches('"').to_string();
        let launch = Launch::Exe { path: path.clone() };
        self.found.insert(slug.clone(), entry(&slug, name, CatalogKind::Registry, launch, Some(path)));
    }

    /// Extra source (not in Go): programs registered only under `Uninstall`.
    fn uninstall(&mut self, u: &UninstallRaw) {
        let name = u.display_name.trim();
        let exe_base = base_name(&u.exe).to_lowercase();
        if name.is_empty() || u.exe.is_empty() || is_ignored_app(name) || is_ignored_exe(&exe_base) {
            return;
        }
        let slug = slugify(name);
        let norm = lower_target(&u.exe);
        if slug.is_empty() || is_ignored_app(&slug) || self.found.contains_key(&slug) {
            return;
        }
        if self.seen_targets.contains_key(&norm) || self.seen_targets.contains_key(&exe_base) {
            return;
        }
        self.seen_targets.insert(norm, slug.clone());
        self.seen_targets.insert(exe_base, slug.clone());
        let launch = Launch::Exe { path: u.exe.clone() };
        self.found.insert(slug.clone(), entry(&slug, name, CatalogKind::Uninstall, launch, Some(u.exe.clone())));
    }

    fn steam(&mut self, raw: &RawScan) {
        if let Some(exe) = &raw.steam_exe {
            let launch = Launch::Exe { path: exe.clone() };
            self.found.insert("steam".into(), entry("steam", "Steam", CatalogKind::Steam, launch, Some(exe.clone())));
        }
        for (id, name) in &raw.steam_games {
            if id.is_empty() || name.is_empty() || is_ignored_app(name) {
                continue;
            }
            let slug = slugify(name);
            if slug.is_empty() || self.found.contains_key(&slug) {
                continue;
            }
            let launch = Launch::Url { url: format!("steam://rungameid/{id}") };
            self.found.insert(slug.clone(), entry(&slug, name, CatalogKind::Steam, launch, raw.steam_exe.clone()));
        }
    }

    /// Go `scanIDEsList` + the "add if slug is free" step of `Scan`.
    fn ides(&mut self, raw: &RawScan, exists: &dyn Fn(&str) -> bool) {
        let mut ides: Vec<(String, String, String)> = Vec::new(); // slug, name, path
        let mut seen_paths: Vec<String> = Vec::new();
        let mut add = |ides: &mut Vec<(String, String, String)>, slug: &str, name: &str, path: &str| {
            if path.is_empty() {
                return;
            }
            let norm = path.replace('/', "\\").to_lowercase();
            if seen_paths.contains(&norm) || !exists(path) {
                return;
            }
            if let Some(prev) = ides.iter_mut().find(|i| i.0 == slug) {
                if path.to_lowercase().ends_with("64.exe") && !prev.2.to_lowercase().ends_with("64.exe") {
                    prev.2 = path.to_string();
                    seen_paths.push(norm);
                }
                return;
            }
            seen_paths.push(norm);
            ides.push((slug.to_string(), name.to_string(), path.to_string()));
        };
        // Known install locations and JetBrains folders (already checked on disk by the scanner).
        for f in &raw.ides {
            add(&mut ides, &f.slug, &f.name, &f.path);
        }
        // Whatever the other sources found (sorted by slug: Go iterated a map).
        for app in self.found.values() {
            let resolved = match &app.launch {
                Launch::Exe { path } => path.clone(),
                Launch::Shortcut { path, target } => target.clone().unwrap_or_else(|| path.clone()),
                _ => continue,
            };
            if let Some((slug, name)) = canonical_ide_info(&app.name, &app.id, &resolved) {
                add(&mut ides, slug, name, &resolved);
            }
        }
        for f in &raw.ides_late {
            add(&mut ides, &f.slug, &f.name, &f.path);
        }
        for (slug, name, path) in ides {
            if !self.found.contains_key(&slug) {
                let launch = Launch::Exe { path: path.clone() };
                self.found.insert(slug.clone(), entry(&slug, &name, CatalogKind::Ide, launch, Some(path)));
            }
        }
    }
}

/// Apply every Go rule in Go order (shortcuts, programs, AppsFolder, registry, Steam, IDEs).
/// `exists` is the only file-system question (used for IDE paths). Apps come out sorted by id,
/// followed by projects (sorted by lowercase name).
pub fn merge(raw: &RawScan, exists: &dyn Fn(&str) -> bool) -> Vec<CatalogEntry> {
    let mut m = Merger::new();
    for s in &raw.shortcuts {
        m.shortcut(s);
    }
    for p in &raw.programs {
        m.program(p);
    }
    for (n, id) in &raw.apps_folder {
        m.apps_folder(n, id);
    }
    for (k, v) in &raw.app_paths {
        m.app_path(k, v);
    }
    for u in &raw.uninstall {
        m.uninstall(u);
    }
    m.steam(raw);
    m.ides(raw, exists);
    let mut out: Vec<CatalogEntry> = m.found.into_values().collect();
    let mut projects: Vec<&ProjectInfo> = raw.projects.iter().collect();
    projects.sort_by_key(|p| p.name.to_lowercase());
    let mut seen = std::collections::HashSet::new();
    for p in projects {
        let key = p.path.to_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        let id = format!("project:{key}");
        let launch = Launch::Project { path: p.path.clone(), project_type: p.project_type.clone() };
        let mut e = entry(&id, &p.name, CatalogKind::Project, launch, None);
        e.keywords.push(p.project_type.to_lowercase());
        out.push(e);
    }
    out
}

/// Incremental rescan: replace only the sources named in `changed` and merge again.
/// Merging is cheap (no I/O), so the cached sources are simply reused as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Shortcuts,
    Programs,
    AppsFolder,
    Registry,
    Steam,
    Ides,
    Projects,
}

impl RawScan {
    /// Take `fresh`'s data for the listed sources, keep ours for the rest.
    pub fn update_from(&mut self, fresh: RawScan, changed: &[Source]) {
        for s in changed {
            match s {
                Source::Shortcuts => self.shortcuts = fresh.shortcuts.clone(),
                Source::Programs => self.programs = fresh.programs.clone(),
                Source::AppsFolder => self.apps_folder = fresh.apps_folder.clone(),
                Source::Registry => {
                    self.app_paths = fresh.app_paths.clone();
                    self.uninstall = fresh.uninstall.clone();
                }
                Source::Steam => {
                    self.steam_exe = fresh.steam_exe.clone();
                    self.steam_games = fresh.steam_games.clone();
                }
                Source::Ides => {
                    self.ides = fresh.ides.clone();
                    self.ides_late = fresh.ides_late.clone();
                }
                Source::Projects => self.projects = fresh.projects.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests;
