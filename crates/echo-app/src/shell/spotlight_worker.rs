//! Blocking search and shell calls. The UI only exchanges small request/result messages.
use echo_core::{
    bar_apps,
    catalog::CatalogEntry,
    projects::AliasStore,
    settings_store,
    slash::{self, RecordAction, Surface},
    spotlight::{self, Intent, Row, RowIcon},
    system_tools,
    widgets::{Effect, Widget},
};
use echo_platform::scan::files::{next_request, FileIndexService};
use echo_platform::{
    icons::{IconBitmap, IconService},
    launcher,
    scan::{CatalogScanner, ScanOptions, ALL_SOURCES},
    uiloop::{self, Event},
    warn,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::{Duration, Instant},
};

use super::row_icons::{self, Loaded, Look, Memory};
use super::slash_exec::{self, ActionExec};

pub enum Request {
    /// The icons of the rows found are loaded for this look.
    Query(u64, String, Look),
    Close,
    Execute(Intent, Operation),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Open,
    Admin,
    Reveal,
    Copy,
    OpenWith,
    Pin,
    Unpin,
}
/// The rows of a query with the icons already known, then the other icons as they are found.
pub struct Reply {
    pub generation: u64,
    pub rows: Option<Vec<Row>>,
    pub icons: Loaded,
}

/// Icons found within this time are shown together, so that a list is not redrawn for each.
const TOGETHER: Duration = Duration::from_millis(40);

/// Loads the `missing` icons until all are answered or another request comes, which it returns.
fn load_icons(
    missing: Vec<RowIcon>,
    memory: &mut Memory,
    load: impl Fn(&RowIcon) -> Option<Arc<IconBitmap>>,
    mut next: impl FnMut() -> Option<Request>,
    mut show: impl FnMut(Loaded),
) -> Option<Request> {
    let mut batch = Loaded::new();
    let mut since = Instant::now();
    for icon in missing {
        if let Some(request) = next() {
            return Some(request);
        }
        let bitmap = load(&icon);
        batch.extend(bitmap.clone().map(|b| (icon.clone(), b)));
        memory.put(icon, bitmap);
        if since.elapsed() >= TOGETHER && !batch.is_empty() {
            show(std::mem::take(&mut batch));
            since = Instant::now();
        }
    }
    if !batch.is_empty() {
        show(batch);
    }
    None
}

pub enum ExecOutcome {
    Close,
    SettingsChanged,
    Widget { prompt: String, widget: Box<Widget>, effect: Option<Effect>, settings_changed: bool },
    Ask(String),
    ChatCommand(String),
    OpenSettings,
    Record { action: RecordAction, arg: String },
}

pub struct Worker {
    pub tx: Sender<Request>,
    pub rx: Receiver<Reply>,
    pub outcomes: Receiver<ExecOutcome>,
}

fn ensure_catalog(entries: &mut Option<Vec<CatalogEntry>>) -> &[CatalogEntry] {
    entries.get_or_insert_with(|| {
        let mut scan = CatalogScanner::new(ScanOptions::default());
        scan.rescan(&ALL_SOURCES);
        scan.entries()
    })
}

impl Worker {
    pub fn start(dir: &Path) -> std::io::Result<Self> {
        Self::searching(dir, echo_platform::scan::files::default_roots)
    }

    /// `roots` are the folders searched for files, asked for with the first such search.
    pub(super) fn searching(dir: &Path, roots: impl Fn() -> Vec<PathBuf> + Send + 'static) -> std::io::Result<Self> {
        let (tx, requests) = mpsc::channel();
        let (replies, rx) = mpsc::channel();
        let (outcomes_tx, outcomes) = mpsc::channel();
        let dir = dir.to_owned();
        std::thread::Builder::new().name("echo-spotlight-search".into()).spawn(move || {
            let mut entries: Option<Vec<CatalogEntry>> = None;
            let mut aliases = AliasStore::in_data_dir(&dir);
            let mut files: Option<FileIndexService> = None;
            // `Memory` keeps the pictures, so the service needs no memory of its own.
            let icons = IconService::new(&dir, 0);
            let mut memory = Memory::default();
            let mut pending = None;
            while let Some(request) = pending.take().or_else(|| next_request(&requests, files.as_ref())) {
                match request {
                    Request::Close => {
                        files.iter().for_each(FileIndexService::unload);
                        memory.clear();
                    }
                    Request::Execute(intent, op) => {
                        let catalog = ensure_catalog(&mut entries);
                        aliases.load();
                        let out = execute_with_outcome(intent, op, catalog, &aliases, &dir);
                        if outcomes_tx.send(out).is_ok() {
                            uiloop::post(Event::WorkerReady);
                        }
                    }
                    Request::Query(mut generation, mut query, mut look) => {
                        // Replace queued type-ahead, but never discard an action or close request.
                        let mut closed = false;
                        while let Ok(next) = requests.try_recv() {
                            match next {
                                Request::Query(g, q, l) => {
                                    generation = g;
                                    query = q;
                                    look = l;
                                    closed = false;
                                }
                                Request::Close => {
                                    files.iter().for_each(FileIndexService::unload);
                                    memory.clear();
                                    closed = true;
                                }
                                Request::Execute(intent, op) => {
                                    let catalog = ensure_catalog(&mut entries);
                                    aliases.load();
                                    let out = execute_with_outcome(intent, op, catalog, &aliases, &dir);
                                    if outcomes_tx.send(out).is_ok() {
                                        uiloop::post(Event::WorkerReady);
                                    }
                                }
                            }
                        }
                        if closed {
                            continue;
                        }
                        let catalog = ensure_catalog(&mut entries);
                        aliases.load();
                        let workflows = slash_exec::all_workflows(&dir, &aliases);
                        // Asked every time: the language can change while the worker lives.
                        let mut rows = spotlight::search_with_workflows(
                            &query,
                            catalog,
                            aliases.list(),
                            &workflows,
                            language_code(),
                        );
                        if query.trim().chars().count() >= 2 && !query.starts_with('/') {
                            let service = files.get_or_insert_with(|| {
                                FileIndexService::new(dir.join("files.idx"), roots(), Vec::new())
                            });
                            if let Some(found) = service.search(&[query.trim()]) {
                                let found = found.into_iter().take(8).map(|f| file_row(f.name, f.path, f.is_dir));
                                add_files(&mut rows, found.collect());
                            }
                        }
                        let (known, missing) = memory.split(&rows, look);
                        if replies.send(Reply { generation, rows: Some(rows), icons: known }).is_err() {
                            break;
                        }
                        uiloop::post(Event::WorkerReady);
                        pending = load_icons(
                            missing,
                            &mut memory,
                            |icon| row_icons::load(&icons, icon, look),
                            || loop {
                                match requests.try_recv().ok()? {
                                    // A command leaves the rows on show: their icons still come.
                                    Request::Execute(intent, op) => {
                                        let catalog = ensure_catalog(&mut entries);
                                        aliases.load();
                                        let out = execute_with_outcome(intent, op, catalog, &aliases, &dir);
                                        if outcomes_tx.send(out).is_ok() {
                                            uiloop::post(Event::WorkerReady);
                                        }
                                    }
                                    other => return Some(other),
                                }
                            },
                            |icons| {
                                if replies.send(Reply { generation, rows: None, icons }).is_ok() {
                                    uiloop::post(Event::WorkerReady);
                                }
                            },
                        );
                    }
                }
            }
        })?;
        Ok(Self { tx, rx, outcomes })
    }
}

fn file_row(name: String, path: String, is_dir: bool) -> Row {
    Row {
        title: name,
        detail: path.clone(),
        group: "Files",
        icon: Some(spotlight::file_icon(&path, is_dir)),
        intent: Intent::Target(path.clone()),
        path: Some(path),
    }
}

/// Files go before the question to Echo.
fn add_files(rows: &mut Vec<Row>, files: Vec<Row>) {
    let at = rows.iter().position(|r| matches!(r.intent, Intent::Ask(_))).unwrap_or(rows.len());
    rows.splice(at..at, files);
}

/// The interface language as the search takes it.
fn language_code() -> &'static str {
    if echo_core::i18n::language() == echo_core::i18n::Language::Uk {
        "uk"
    } else {
        "en"
    }
}

fn open(target: &str, args: &str, cwd: Option<&str>, admin: bool) {
    if let Err(e) = launcher::open(target, args, cwd, admin) {
        warn!("Spotlight launch: {e}");
    }
}

pub(super) fn execute(intent: Intent, op: Operation, entries: &[CatalogEntry], aliases: &AliasStore, dir: &Path) {
    let _ = execute_with_outcome(intent, op, entries, aliases, dir);
}

fn pin_or_unpin(dir: &Path, target: &str, entries: &[CatalogEntry], pin: bool) -> bool {
    let name = entries.iter().find(|e| spotlight::target(&e.launch) == target).map_or("", |e| e.name.as_str());
    let Some(pin_target) = echo_platform::windows::pins::pin_from_target(target, name) else {
        return false;
    };
    let windows_pins = echo_platform::windows::pins::load(&echo_platform::windows::pins::sources());
    let before = settings_store::load(dir).0.bar_layout;
    let res = settings_store::update(dir, |s| {
        if pin {
            bar_apps::pin_app(s, &windows_pins, &pin_target);
        } else {
            bar_apps::unpin_app(s, &windows_pins, &pin_target.identity);
        }
    });
    match res {
        Ok(after) => after.bar_layout != before,
        Err(e) => {
            warn!("Spotlight pin: {e}");
            false
        }
    }
}

fn execute_with_outcome(
    intent: Intent,
    op: Operation,
    entries: &[CatalogEntry],
    aliases: &AliasStore,
    dir: &Path,
) -> ExecOutcome {
    if let Intent::Target(path) = &intent {
        match op {
            Operation::Reveal => {
                if let Err(e) = launcher::reveal(path) {
                    warn!("Spotlight reveal: {e}");
                }
                return ExecOutcome::Close;
            }
            Operation::OpenWith => {
                if let Err(e) = launcher::open_with(path) {
                    warn!("Spotlight open with: {e}");
                }
                return ExecOutcome::Close;
            }
            Operation::Copy => {
                copy(path);
                return ExecOutcome::Close;
            }
            Operation::Pin | Operation::Unpin => {
                return if pin_or_unpin(dir, path, entries, op == Operation::Pin) {
                    ExecOutcome::SettingsChanged
                } else {
                    ExecOutcome::Close
                };
            }
            _ => {}
        }
    }
    let admin = op == Operation::Admin;
    match intent {
        Intent::Target(t) => {
            open(&t, "", None, admin);
            ExecOutcome::Close
        }
        Intent::Copy(text) => {
            copy(&text);
            ExecOutcome::Close
        }
        Intent::Tool(id) => {
            if let Some(tool) = system_tools::by_id(id) {
                let l = tool.launch(admin);
                open(&l.target, &l.args, None, l.admin);
            }
            ExecOutcome::Close
        }
        Intent::Ask(prompt) => ExecOutcome::Ask(prompt),
        Intent::Alias(alias) => {
            if slash_exec::perform_alias(&alias, entries, aliases, admin) {
                ExecOutcome::Close
            } else {
                let line = format!("/{alias}");
                run_slash_outcome(&line, dir, entries, aliases, admin)
            }
        }
        Intent::Slash(text) => run_slash_outcome(&text, dir, entries, aliases, admin),
    }
}

fn run_slash_outcome(
    line: &str,
    dir: &Path,
    entries: &[CatalogEntry],
    aliases: &AliasStore,
    admin: bool,
) -> ExecOutcome {
    let trimmed = line.trim();
    if trimmed.starts_with('/') && echo_core::chat::export::parse_command(trimmed).is_some() {
        return ExecOutcome::ChatCommand(trimmed.to_string());
    }
    let action = match slash_exec::run_line(trimmed, dir, entries, aliases) {
        Ok(action) => action,
        Err(err) => {
            return ExecOutcome::Widget {
                prompt: trimmed.to_string(),
                widget: Box::new(Widget::Text { title: trimmed.to_string(), body: err }),
                effect: None,
                settings_changed: false,
            };
        }
    };
    match slash_exec::execute_action(action, trimmed, Surface::Spotlight, dir, entries, aliases, admin) {
        ActionExec::Widget { widget, effect, settings_changed } => {
            ExecOutcome::Widget { prompt: trimmed.to_string(), widget, effect, settings_changed }
        }
        ActionExec::Performed => ExecOutcome::Close,
        ActionExec::OpenSettings => ExecOutcome::OpenSettings,
        ActionExec::Record { action, arg } => ExecOutcome::Record { action, arg },
        ActionExec::ScreenCapture { .. } => ExecOutcome::ChatCommand(trimmed.to_string()),
        ActionExec::HandOffChat(cmd) => ExecOutcome::ChatCommand(cmd),
        ActionExec::AskAi(prompt) => ExecOutcome::Ask(prompt),
        ActionExec::Failed(msg) => ExecOutcome::Widget {
            prompt: trimmed.to_string(),
            widget: Box::new(Widget::Text { title: trimmed.to_string(), body: msg }),
            effect: None,
            settings_changed: false,
        },
    }
}

/// Carries out the actions that only need the shell; `false` for the rest.
pub(super) fn perform(action: &slash::Action, apps: &[slash::AppItem], admin: bool) -> bool {
    match action {
        slash::Action::OpenTerminal => open("wt.exe", "", None, admin),
        slash::Action::OpenBrowser { url } => {
            let target = slash::normalize_browser_target(url.as_deref().unwrap_or("https://www.google.com"));
            open(&target, "", None, false)
        }
        slash::Action::OpenRecycleBin => open("shell:RecycleBinFolder", "", None, false),
        slash::Action::LaunchTarget { target, args } => open(target, args, None, admin),
        slash::Action::LaunchApp { slug, args } => match apps.iter().find(|a| &a.slug == slug) {
            Some(a) => open(&a.exec_path, args, None, admin),
            None => return false,
        },
        slash::Action::OpenProject { path, .. } => open(path, "", None, admin),
        _ => return false,
    }
    true
}
fn copy(text: &str) {
    if std::env::var_os("ECHO_TEST").is_some() {
        return;
    }
    if let Err(e) = echo_platform::screen::set_clipboard_text(text) {
        warn!("Spotlight copy: {e}");
    }
}

/// What the picture of Spotlight is asked, in the interface language.
pub fn sample_query() -> &'static str {
    if language_code() == "uk" {
        "погода"
    } else {
        "weather"
    }
}

/// Made-up apps and files, searched the way the live window does it.
pub fn sample(query: &str) -> Vec<Row> {
    use echo_core::catalog::{slugify, CatalogKind, Launch};
    let uk = language_code() == "uk";
    let apps = if uk {
        [("Погода на мапі", "Map"), ("Погода поштою", "Mail"), ("Редактор", "Editor"), ("Термінал", "Terminal")]
    } else {
        [("Weather Map", "Map"), ("Weather Mail", "Mail"), ("Editor", "Editor"), ("Terminal", "Terminal")]
    };
    let entries: Vec<CatalogEntry> = apps
        .into_iter()
        .map(|(name, exe)| CatalogEntry {
            id: slugify(name),
            name: name.into(),
            kind: CatalogKind::Programs,
            launch: Launch::Exe { path: format!(r"C:\Apps\{exe}\{}.exe", exe.to_lowercase()) },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        })
        .collect();
    let workflows = if query.starts_with('/') {
        vec![slash::WorkflowItem { alias: "work".into(), name: "Work day".into() }]
    } else {
        Vec::new()
    };
    let mut rows = spotlight::search_with_workflows(query, &entries, &[], &workflows, language_code());
    if query.trim().chars().count() < 2 || query.starts_with('/') {
        return rows;
    }
    let files = if uk {
        [("Погода в горах, фото", true), ("Погода на вихідні.pdf", false)]
    } else {
        [("Mountain weather photos", true), ("Weekend weather.pdf", false)]
    };
    let typed = query.trim().to_lowercase();
    let found: Vec<Row> = files
        .into_iter()
        .filter(|(name, _)| name.to_lowercase().contains(&typed))
        .map(|(name, is_dir)| file_row(name.into(), format!(r"D:\Documents\{name}"), is_dir))
        .collect();
    add_files(&mut rows, found);
    rows
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    const LOOK: Look = Look { px: 24, dark: true };

    fn kinds(n: usize) -> Vec<RowIcon> {
        (0..n).map(|i| RowIcon::Type(format!(".{i}"))).collect()
    }
    fn some(_: &RowIcon) -> Option<Arc<IconBitmap>> {
        Some(Arc::new(IconBitmap { width: 1, height: 1, bgra: vec![255; 4] }))
    }

    #[test]
    fn a_newer_query_stops_the_icons_of_the_old_one() {
        let (mut memory, loaded) = (Memory::default(), std::cell::Cell::new(0));
        let load = |icon: &RowIcon| {
            loaded.set(loaded.get() + 1);
            some(icon)
        };
        let typed = || (loaded.get() == 2).then(|| Request::Query(8, "ab".into(), LOOK));
        let next = load_icons(kinds(5), &mut memory, load, typed, |_| panic!("nobody waits for these"));
        assert!(matches!(next, Some(Request::Query(8, ..))));
        assert_eq!(loaded.get(), 2);
    }

    #[test]
    fn found_icons_are_shown_together_and_misses_are_not_shown() {
        let (mut memory, mut shown) = (Memory::default(), Vec::new());
        let load = |icon: &RowIcon| if *icon == RowIcon::Type(".1".into()) { None } else { some(icon) };
        assert!(load_icons(kinds(3), &mut memory, load, || None, |i| shown.extend(i)).is_none());
        assert_eq!(
            shown.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>(),
            [kinds(1), kinds(3)[2..].to_vec()].concat()
        );
    }

    /// The whole way: rows first, then icons of the real worker for a file every Windows has.
    #[test]
    fn rows_come_before_their_icons() {
        let dir = std::env::temp_dir().join(format!("echo-row-icons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let worker = Worker::searching(&dir, Vec::new).unwrap();
        worker.tx.send(Request::Query(1, "/".into(), LOOK)).unwrap();
        let wait = Duration::from_secs(60);
        let first = worker.rx.recv_timeout(wait).expect("rows");
        assert!(first.rows.is_some() && first.icons.is_empty());
        worker.tx.send(Request::Query(2, "appwiz".into(), LOOK)).unwrap();
        let rows = worker.rx.recv_timeout(wait).expect("rows");
        assert!(rows.generation == 2 && rows.icons.is_empty());
        let tool = RowIcon::Tool("appwiz");
        assert!(rows.rows.unwrap().iter().any(|r| r.icon == Some(tool.clone())));
        let mut icons = Loaded::new();
        while !icons.iter().any(|(i, _)| *i == tool) {
            let reply = worker.rx.recv_timeout(wait).expect("icons");
            assert!(reply.rows.is_none() && reply.generation == 2);
            icons.extend(reply.icons);
        }
        // Asked again, the icon comes with the rows.
        worker.tx.send(Request::Query(3, "appwiz".into(), LOOK)).unwrap();
        let again = loop {
            let reply = worker.rx.recv_timeout(wait).expect("rows");
            if reply.generation == 3 {
                break reply;
            }
        };
        assert!(again.rows.is_some() && again.icons.iter().any(|(i, _)| *i == tool));
        drop(worker);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;

    /// A test binary's launcher only records what it was asked to open.
    #[test]
    fn a_tool_row_reaches_the_launcher_with_its_arguments() {
        let log = std::env::var_os("ECHO_TEST_LAUNCH_LOG").unwrap_or_else(|| {
            let path = std::env::temp_dir().join(format!("echo-tool-launch-{}.log", std::process::id()));
            std::env::set_var("ECHO_TEST_LAUNCH_LOG", &path);
            path.into_os_string()
        });
        let dir = std::env::temp_dir();
        let aliases = AliasStore::in_data_dir(&dir);
        execute(Intent::Tool("appwiz"), Operation::Admin, &[], &aliases, &dir);
        execute(Intent::Tool("apps"), Operation::Admin, &[], &aliases, &dir);
        let said = std::fs::read_to_string(log).unwrap_or_default();
        assert!(said.lines().any(|l| l.contains("runas ") && l.contains("control.exe appwiz.cpl ")), "{said}");
        assert!(said.lines().any(|l| l.contains("open ms-settings:appsfeatures ")), "{said}");
    }
}
