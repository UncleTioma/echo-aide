//! Bar faces and asynchronous work for the remaining utility widgets.
use super::{
    actions::Notice,
    lucide::{self, Icon},
    quick_view::{QuickMsg, View},
    view::{BarData, Msg, PanelKind},
    widgets::Runner,
};
use echo_core::{
    bar_projects::{self as card, FlowButton, ProjectsCard},
    bar_tools::{Calculator, IpCalculator, RadioChip, RecycleState},
    downloads::{DownloadFile, DownloadsData, DownloadsStatus, FileKind, MAX_RECENT},
    i18n::tr,
    projects::{launcher::ProjectLauncher, IdeFound},
    textbox::TextBox,
    widgets::{Effect, NewsData, ProjectRow, Update, WorkflowConfirmPrompt},
    workflows::WorkflowService,
};
use echo_ui::{Rect, Role, ScrollModel, Spec, TextAlign, TextOpts, TextStyle, Ui};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq)]
pub enum ToolMsg {
    Close,
    RecycleOpen,
    CalcKey(String),
    CalcExample(String),
    Copy(String),
    IpCopy {
        key: &'static str,
        value: String,
    },
    IpSetPreset(&'static str, u8),
    SplitPage(i8),
    IpSetPage(usize),
    /// Wheel over the projects card: notches towards the end, at `y` DIPs from its top.
    ProjectsWheel {
        notches: f32,
        y: f32,
    },
    ProjectOpen(usize),
    RecentOpen(usize),
    IdePicker,
    IdeSelect(usize),
    IdeBrowse,
    /// Opens or closes the list of project folders.
    RootsToggle,
    RootAdd,
    RootRemove(usize),
    FlowRun(usize),
    FlowConfirm(bool),
    DownloadOpen(usize),
    DownloadReveal(usize),
    DownloadsOpenFolder,
}

#[derive(Default)]
pub struct ToolsData {
    pub recycle: RecycleState,
    pub recycle_error: Option<String>,
    pub calculator: Calculator,
    pub ip: IpCalculator,
    pub ip_ui: super::popups::IpCalcUi,
    pub card: ProjectsCard,
    pub projects: Vec<ProjectRow>,
    pub projects_loading: bool,
    pub projects_error: Option<String>,
    pub flow_progress: Option<String>,
    pub flow_confirm: Option<WorkflowConfirmPrompt>,
    pub news: Option<NewsData>,
    pub copied: bool,
    pub downloads: DownloadsData,
    pub downloads_scroll: ScrollModel,
}
#[derive(Default)]
pub struct Tools {
    runner: Option<Runner>,
    recycle_rx: Option<mpsc::Receiver<Result<RecycleState, String>>>,
    projects_rx: Option<mpsc::Receiver<ProjectsAnswer>>,
    last_read: Option<Instant>,
    status_rx: Option<mpsc::Receiver<echo_core::bar_tools::BarQuickState>>,
    last_status: Option<Instant>,
    status_stale: bool,
    last_news: Option<Instant>,
    copied_until: Option<Instant>,
    flow_alias: Option<String>,
    notices: Vec<Notice>,
    downloads_rx: Option<mpsc::Receiver<echo_platform::downloads::ReadOutcome>>,
    downloads_watch: Option<echo_platform::dirwatch::DirWatch>,
    downloads_watch_dir: Option<PathBuf>,
    downloads_dirty: Arc<AtomicBool>,
    downloads_loaded_once: bool,
}
impl Tools {
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    pub fn reset_news(&mut self) {
        self.last_news = None;
    }

    fn runner(&mut self, dir: &Path) -> &mut Runner {
        self.runner.get_or_insert_with(|| Runner::reloading(dir))
    }
    pub fn refresh(&mut self, dir: &Path, data: &BarData, visible: bool) {
        if !visible {
            return;
        }
        let has = |id| data.layout.entries.iter().any(|e| e.id == id);
        if has("recycle_bin")
            && self.recycle_rx.is_none()
            && self.last_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            self.read_recycle(false);
        }
        let needs = echo_core::bar_tools::BarQuickNeeds::placed(&data.layout);
        if needs.any()
            && self.status_rx.is_none()
            && self.last_status.is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new().name("echo-bar-status".into()).spawn(move || {
                let answer = echo_platform::quick::bar_status::read_windows(needs);
                let _ = tx.send(answer);
                echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
            });
            if spawned.is_ok() {
                self.status_rx = Some(rx);
                self.last_status = Some(Instant::now());
                self.status_stale = false;
            }
        }
        if has("news") && self.last_news.is_none_or(|t| t.elapsed() >= Duration::from_secs(600)) {
            self.last_news = Some(Instant::now());
            self.runner(dir).perform(
                "bar-news",
                Effect::News { topic: echo_core::bar_tools::bar_news_topic(&data.layout).into(), force: false },
            );
        }
    }
    fn read_recycle(&mut self, open: bool) {
        if self.recycle_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("echo-recycle-bin".into()).spawn(move || {
            let mut bin = echo_platform::recycle_bin::WindowsRecycleBin;
            let answer = recycle_request(&mut bin, open);
            let _ = tx.send(answer);
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
        if spawned.is_ok() {
            self.recycle_rx = Some(rx);
            self.last_read = Some(Instant::now());
        }
    }
    /// Each opening: the cached list, recent projects and editors first, then a rescan.
    pub fn projects(&mut self, dir: &Path, data: &mut BarData) {
        data.tools.card.picker = false;
        data.tools.card.editing = false;
        data.tools.card.scroll = 0.0;
        self.scan(dir, data);
    }
    fn open_path(&mut self, dir: &Path, data: &mut BarData, path: Option<String>) {
        if let Some(path) = path {
            data.tools.projects_error = None;
            data.tools.card.picker = false;
            self.runner(dir).perform("bar-open-project", Effect::OpenProject(path));
        }
    }
    fn save_ide(&self, dir: &Path, data: &mut BarData, ide: String) {
        let saved = echo_core::settings_store::update(dir, |s| s.preferred_ide = ide.clone());
        data.tools.card.picker = false;
        match saved {
            Ok(_) => data.tools.card.preferred = ide,
            Err(_) => data.tools.projects_error = Some(tr("Failed to save IDE").into()),
        }
    }
    /// Saves the folders and scans them again.
    fn save_roots(&mut self, dir: &Path, data: &mut BarData, roots: String) {
        if echo_core::settings_store::update(dir, |s| s.project_roots = roots.clone()).is_err() {
            data.tools.projects_error = Some(tr("Failed to save folders").into());
            return;
        }
        data.tools.card.roots = card::root_list(&roots);
        // A scan of the old folders that is still running reports to a closed channel.
        self.projects_rx = None;
        self.scan(dir, data);
    }
    fn scan(&mut self, dir: &Path, data: &mut BarData) {
        data.tools.projects_error = None;
        if self.projects_rx.is_some() {
            return;
        }
        data.tools.projects_loading = true;
        let (tx, rx) = mpsc::channel();
        let dir = dir.to_path_buf();
        let spawned =
            std::thread::Builder::new().name("echo-bar-projects".into()).spawn(move || read_projects(&dir, &tx));
        if spawned.is_ok() {
            self.projects_rx = Some(rx);
        }
    }
    pub fn apply(&mut self, msg: ToolMsg, dir: &Path, data: &mut BarData) {
        match msg {
            ToolMsg::RecycleOpen if data.tools.recycle.available => self.read_recycle(true),
            ToolMsg::CalcKey(key) => data.tools.calculator.press(&key),
            ToolMsg::CalcExample(value) => {
                data.tools.calculator.input = TextBox::new();
                data.tools.calculator.input.insert(&value);
            }
            ToolMsg::Copy(value) => {
                #[cfg(not(test))]
                if std::env::var_os("ECHO_TEST").is_none() {
                    self.runner(dir).perform("bar-copy", Effect::Copy(value));
                }
                #[cfg(test)]
                let _ = (dir, value);
                data.tools.copied = true;
                self.copied_until = Some(Instant::now() + Duration::from_secs(2));
            }
            ToolMsg::IpCopy { key, value } => {
                #[cfg(not(test))]
                if std::env::var_os("ECHO_TEST").is_none() {
                    self.runner(dir).perform("bar-copy", Effect::Copy(value));
                }
                #[cfg(test)]
                let _ = (dir, value);
                data.tools.ip.mark_copied(Some(key));
                self.copied_until = Some(Instant::now() + Duration::from_secs(2));
            }
            ToolMsg::IpSetPreset(ip, cidr) => {
                data.tools.ip.apply_preset(ip, cidr);
                data.tools.ip_ui.inner_scroll.scroll_to(0.0);
            }
            ToolMsg::SplitPage(delta) => {
                data.tools.ip.turn(delta);
                data.tools.ip_ui.inner_scroll.scroll_to(0.0);
            }
            ToolMsg::IpSetPage(page) => {
                data.tools.ip.set_page(page);
                data.tools.ip_ui.inner_scroll.scroll_to(0.0);
            }
            ToolMsg::ProjectsWheel { notches, y } => {
                let projects = data.tools.projects.len();
                let layout = data.tools.card.layout(projects, data.tools.projects_error.is_some());
                let over_picker = layout.picker.is_some_and(|(top, h)| y >= top && y < top + h);
                data.tools.card.wheel(notches, over_picker, projects);
            }
            ToolMsg::ProjectOpen(index) => {
                let path = data.tools.projects.get(index).map(|p| p.path.clone());
                self.open_path(dir, data, path);
            }
            ToolMsg::RecentOpen(index) => {
                let path = data.tools.card.recent.get(index).map(|p| p.path.clone());
                self.open_path(dir, data, path);
            }
            ToolMsg::IdePicker => {
                data.tools.card.picker = !data.tools.card.picker;
                data.tools.card.picker_scroll = 0.0;
            }
            ToolMsg::IdeSelect(index) => {
                if let Some(slug) = data.tools.card.ides.get(index).map(|i| i.slug.clone()) {
                    self.save_ide(dir, data, slug);
                }
            }
            ToolMsg::IdeBrowse if self.projects_rx.is_none() => {
                // The file dialog blocks, so it gets its own thread.
                let (tx, rx) = mpsc::channel();
                let spawned = std::thread::Builder::new().name("echo-pick-ide".into()).spawn(move || {
                    if let Some(exe) = echo_platform::browse_dialog::pick_executable_file() {
                        send(&tx, ProjectsAnswer::Picked(exe.to_string_lossy().into_owned()));
                    }
                });
                if spawned.is_ok() {
                    self.projects_rx = Some(rx);
                }
            }
            ToolMsg::RootsToggle => {
                data.tools.card.editing = !data.tools.card.editing;
                data.tools.card.picker = false;
            }
            // The folder dialog blocks, so it gets its own thread.
            ToolMsg::RootAdd if self.projects_rx.is_none() => {
                let (tx, rx) = mpsc::channel();
                let spawned = std::thread::Builder::new().name("echo-pick-root".into()).spawn(move || {
                    if let Some(folder) = echo_platform::browse_dialog::pick_folder() {
                        send(&tx, ProjectsAnswer::Folder(folder.to_string_lossy().into_owned()));
                    }
                });
                if spawned.is_ok() {
                    self.projects_rx = Some(rx);
                }
            }
            ToolMsg::RootRemove(index) if index < data.tools.card.roots.len() => {
                let saved = echo_core::settings_store::load(dir).0.project_roots;
                self.save_roots(dir, data, card::remove_root(&saved, index));
            }
            ToolMsg::FlowRun(index) if data.tools.card.running.is_none() => {
                if let Some(alias) = data.tools.card.flows.get(index).map(|f| f.alias.clone()) {
                    data.tools.card.running = Some(alias.clone());
                    data.tools.flow_progress = None;
                    data.tools.flow_confirm = None;
                    data.tools.projects_error = None;
                    self.flow_alias = Some(alias.clone());
                    self.runner(dir).perform("bar-flow", Effect::RunWorkflow(alias));
                }
            }
            ToolMsg::FlowConfirm(approved) => {
                data.tools.flow_confirm = None;
                self.runner(dir).perform("bar-flow", Effect::ConfirmWorkflow(approved));
            }
            ToolMsg::DownloadOpen(index) => {
                if let Some(path) = data.tools.downloads.files.get(index).map(|f| f.path.clone()) {
                    let _ = std::thread::Builder::new().name("echo-downloads-open".into()).spawn(move || {
                        let _ = echo_platform::downloads::open_file(&path);
                    });
                }
            }
            ToolMsg::DownloadReveal(index) => {
                if let Some(path) = data.tools.downloads.files.get(index).map(|f| f.path.clone()) {
                    let _ = std::thread::Builder::new().name("echo-downloads-reveal".into()).spawn(move || {
                        let _ = echo_platform::downloads::reveal_file(&path);
                    });
                }
            }
            ToolMsg::DownloadsOpenFolder => {
                if let Some(folder) = data.tools.downloads.folder.as_ref().map(PathBuf::from) {
                    let _ = std::thread::Builder::new().name("echo-downloads-folder".into()).spawn(move || {
                        let _ = echo_platform::downloads::open_folder(&folder);
                    });
                }
            }
            _ => {}
        }
    }
    pub fn sync_downloads(&mut self, data: &mut BarData, active: bool, force: bool) -> bool {
        if !active {
            self.downloads_watch = None;
            self.downloads_watch_dir = None;
            self.downloads_rx = None;
            return false;
        }
        let mut changed = false;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        if force && data.tools.downloads.now_ms != now_ms {
            data.tools.downloads.now_ms = now_ms;
            changed = true;
        }
        if let Some(rx) = &self.downloads_rx {
            match rx.try_recv() {
                Ok(echo_platform::downloads::ReadOutcome::Ready { folder, files }) => {
                    self.downloads_rx = None;
                    self.downloads_loaded_once = true;
                    data.tools.downloads = DownloadsData {
                        status: DownloadsStatus::Ready,
                        folder: Some(folder.to_string_lossy().into_owned()),
                        files,
                        now_ms,
                    };
                    if self.downloads_watch_dir.as_ref() != Some(&folder) {
                        let dirty = self.downloads_dirty.clone();
                        self.downloads_watch =
                            echo_platform::dirwatch::watch(&folder, Duration::from_millis(350), move || {
                                dirty.store(true, Ordering::SeqCst);
                                echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
                            })
                            .ok();
                        self.downloads_watch_dir = self.downloads_watch.as_ref().map(|_| folder);
                    }
                    changed = true;
                }
                Ok(echo_platform::downloads::ReadOutcome::Unavailable) => {
                    self.downloads_rx = None;
                    self.downloads_loaded_once = true;
                    self.downloads_watch = None;
                    self.downloads_watch_dir = None;
                    if data.tools.downloads.status != DownloadsStatus::Unavailable {
                        data.tools.downloads =
                            DownloadsData { status: DownloadsStatus::Unavailable, now_ms, ..Default::default() };
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.downloads_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let dirty = self.downloads_dirty.swap(false, Ordering::SeqCst);
        if (force || !self.downloads_loaded_once || dirty) && self.downloads_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new().name("echo-downloads-list".into()).spawn(move || {
                let outcome = echo_platform::downloads::list_downloads(MAX_RECENT);
                let _ = tx.send(outcome);
                echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
            });
            if spawned.is_ok() {
                self.downloads_rx = Some(rx);
            }
        }
        changed
    }
    pub fn quick_updated(&mut self) {
        self.status_stale = true;
    }
    pub fn receive(&mut self, dir: &Path, data: &mut BarData) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.status_rx {
            match rx.try_recv() {
                Ok(answer) => {
                    changed |= answer.merge(&mut data.quick.state, data.quick.busy, self.status_stale);
                    self.status_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.status_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(answer) = self.recycle_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.recycle_rx = None;
            match answer {
                Ok(s) => {
                    data.tools.recycle = s;
                    data.tools.recycle_error = None;
                }
                Err(e) => {
                    data.tools.recycle = Default::default();
                    data.tools.recycle_error = Some(e);
                }
            }
            changed = true;
        }
        while let Some(rx) = &self.projects_rx {
            match rx.try_recv() {
                Ok(ProjectsAnswer::Opened(card, rows)) => {
                    let open = std::mem::replace(&mut data.tools.card, *card);
                    data.tools.card.picker = open.picker;
                    data.tools.card.running = open.running;
                    data.tools.card.editing = open.editing;
                    data.tools.projects = rows;
                }
                Ok(ProjectsAnswer::Scanned(rows)) => {
                    data.tools.projects = rows;
                    data.tools.projects_loading = false;
                    data.tools.card.wheel(0.0, false, data.tools.projects.len());
                }
                Ok(ProjectsAnswer::Picked(exe)) => {
                    // A browsed editor is listed by its file name, first.
                    let card = &mut data.tools.card;
                    if !card.ides.iter().any(|i| i.path.eq_ignore_ascii_case(&exe)) {
                        let name = Path::new(&exe)
                            .file_stem()
                            .map_or_else(|| exe.clone(), |n| n.to_string_lossy().into_owned());
                        card.ides.insert(0, IdeFound { slug: exe.clone(), name, path: exe.clone() });
                    }
                    self.save_ide(dir, data, exe);
                }
                Ok(ProjectsAnswer::Folder(folder)) => {
                    let saved = echo_core::settings_store::load(dir).0.project_roots;
                    if let Some(roots) = card::add_root(&saved, &folder) {
                        self.save_roots(dir, data, roots);
                        continue;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    data.tools.projects_loading = false;
                    self.projects_rx = None;
                }
            }
            changed = true;
        }
        if let Some(runner) = &mut self.runner {
            for (_, update) in runner.poll() {
                match update {
                    Update::News(Ok(news)) => data.tools.news = Some(news),
                    Update::RunFailed(error) => {
                        data.tools.projects_error = Some(format!("{}: {error}", tr("Failed to open project")));
                    }
                    Update::WorkflowProgress(text) => {
                        let prefix = self.flow_alias.as_deref().unwrap_or("");
                        let line = if prefix.is_empty() { text.clone() } else { format!("{prefix}: {text}") };
                        data.tools.flow_progress = Some(text);
                        data.tools.flow_confirm = None;
                        self.notices.push(Notice(line));
                    }
                    Update::WorkflowConfirm(prompt) => {
                        data.tools.flow_confirm = Some(prompt);
                    }
                    Update::WorkflowDone(result) => {
                        data.tools.card.running = None;
                        data.tools.flow_progress = None;
                        data.tools.flow_confirm = None;
                        self.flow_alias = None;
                        match result {
                            Ok(message) => {
                                data.tools.projects_error = None;
                                if !message.trim().is_empty() {
                                    self.notices.push(Notice(message));
                                }
                            }
                            Err(error) => {
                                data.tools.projects_error = Some(format!("{}: {error}", tr("Failed to run workflow")));
                                if !error.trim().is_empty() {
                                    self.notices.push(Notice(error));
                                }
                            }
                        }
                    }
                    _ => {}
                }
                changed = true;
            }
        }
        changed
    }
    pub fn expire(&mut self, data: &mut BarData) -> bool {
        if self.copied_until.is_some_and(|t| Instant::now() >= t) {
            self.copied_until = None;
            data.tools.copied = false;
            data.tools.ip.mark_copied(None);
            return true;
        }
        false
    }
    pub fn next_wake(&self) -> Option<Duration> {
        self.copied_until.map(|t| t.saturating_duration_since(Instant::now()))
    }
}

/// What the background threads of the projects card report.
enum ProjectsAnswer {
    Opened(Box<ProjectsCard>, Vec<ProjectRow>),
    Scanned(Vec<ProjectRow>),
    Picked(String),
    Folder(String),
}

fn send(tx: &mpsc::Sender<ProjectsAnswer>, answer: ProjectsAnswer) {
    let _ = tx.send(answer);
    echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
}

fn rows(list: &[echo_core::projects::ProjectInfo]) -> Vec<ProjectRow> {
    list.iter()
        .map(|p| ProjectRow { name: p.name.clone(), path: p.path.clone(), kind: p.project_type.clone() })
        .collect()
}

fn read_projects(dir: &Path, tx: &mpsc::Sender<ProjectsAnswer>) {
    let settings = echo_core::settings_store::load(dir).0;
    let mut launcher = ProjectLauncher::new(Some(dir), &*settings.project_roots, &*settings.preferred_ide);
    let card = ProjectsCard {
        loaded: true,
        recent: rows(launcher.get_recent_projects()),
        ides: echo_platform::scan::installed_ides(),
        preferred: settings.preferred_ide.clone(),
        roots: card::root_list(&settings.project_roots),
        flows: WorkflowService::in_data_dir(dir)
            .get_workflows()
            .into_iter()
            .map(|w| FlowButton { alias: w.alias, name: w.name, project_path: w.project_path })
            .collect(),
        ..Default::default()
    };
    send(tx, ProjectsAnswer::Opened(Box::new(card), rows(launcher.cached_projects())));
    send(tx, ProjectsAnswer::Scanned(rows(launcher.refresh())));
}

fn recycle_request(bin: &mut dyn echo_platform::recycle_bin::RecycleBin, open: bool) -> Result<RecycleState, String> {
    if open {
        bin.open().map_err(|e| e.to_string())?;
    }
    bin.query().map_err(|e| e.to_string())
}

fn hit(ui: &mut Ui<Msg>, r: Rect, name: &str, tip: &str, action: Option<Msg>, checked: Option<bool>) {
    let id = ui.make_id(name);
    let mut spec = Spec::focusable(Role::Button, name);
    spec.action = action;
    spec.focusable = spec.action.is_some();
    spec.tooltip = Some(tip.into());
    spec.checked = checked;
    let enabled = spec.action.is_some();
    spec.cursor = if enabled { echo_ui::Cursor::Hand } else { echo_ui::Cursor::Arrow };
    ui.disabled(!enabled, |ui| {
        let resp = ui.widget(id, r, spec);
        if resp.hovered || resp.focus_visible {
            ui.fill(r, 8.0, ui.theme().hover);
        }
    });
}
/// The old `.bar-tool-chip`: 36x36, accent behind the icon on hover.
fn icon_chip(ui: &mut Ui<Msg>, r: Rect, key: &str, (name, tip): (&str, &str), action: Msg, icon: Icon, open: bool) {
    let t = ui.theme();
    let id = ui.make_id(key);
    let mut spec = Spec::clickable(Role::Button, name, action);
    spec.tooltip = Some(tip.into());
    let resp = ui.widget(id, r, spec);
    let hot = resp.hovered || resp.pressed || open;
    let chip = Rect::new(r.x + (r.w - 36.0) / 2.0, r.y + (r.h - 36.0) / 2.0, 36.0, 36.0);
    if resp.pressed {
        ui.fill(chip, 10.0, t.surface_pressed);
    } else if hot {
        ui.fill(chip, 10.0, t.accent_bg);
    }
    if resp.focus_visible {
        ui.stroke(chip, 10.0, 2.0, t.icon);
    }
    lucide::draw(ui, icon, chip, 18.0, if hot { t.text } else { t.icon });
}
fn tool_chip(ui: &mut Ui<Msg>, r: Rect, name: &str, action: Msg, icon: Icon) {
    icon_chip(ui, r, name, (name, name), action, icon, false);
}
fn label(ui: &mut Ui<Msg>, value: &str, r: Rect, size: f32) {
    ui.draw_text(
        value,
        r,
        &TextStyle::new(size, 400),
        ui.theme().text,
        TextOpts { align: TextAlign::Center, ellipsis: true },
    );
}

pub fn draw(ui: &mut Ui<Msg>, data: &BarData, id: &str, variant: &str, r: Rect, compact: bool, vertical: bool) -> bool {
    let t = ui.theme();
    match id {
        "calculator" | "ipcalc" | "projects" => {
            let (name, _glyph, panel) = match id {
                "calculator" => ("Calculator", '\u{E8EF}', PanelKind::Calculator),
                "ipcalc" => ("IP Calculator", '\u{E968}', PanelKind::IpCalc),
                _ => ("Project Launcher", '\u{E8B7}', PanelKind::Projects),
            };
            let icon = match id {
                "calculator" => Icon::Calculator,
                "ipcalc" => Icon::Network,
                _ => Icon::Code,
            };
            tool_chip(ui, r, tr(name), Msg::Open(panel), icon);
        }
        "news" => news_chip(ui, data, r, compact),
        "downloads" => downloads_chip(ui, data, r),
        "recycle_bin" => {
            if !compact && variant != "icon" {
                let card = Rect::new(r.x, r.y + (r.h - 30.0) / 2.0, r.w, 30.0);
                ui.fill(card, 8.0, t.fill);
                ui.stroke(card, 8.0, 1.0, t.line);
            }
            let s = data.tools.recycle;
            let summary = s.summary();
            let tip = data.tools.recycle_error.as_deref().unwrap_or(&summary);
            hit(ui, r, tr("Recycle Bin"), tip, s.available.then_some(Msg::Tool(ToolMsg::RecycleOpen)), None);
            let icon = compact || variant == "icon";
            let at = if icon { r } else { Rect::new(r.x, r.y, 30.0, r.h) };
            trash(ui, at, s.items > 0, if s.available { t.icon } else { t.text_dim });
            if !icon {
                label(ui, tr("Recycle Bin"), Rect::new(r.x + 30.0, r.y, 84.0, r.h), 12.0);
                label(ui, &summary, Rect::new(r.x + 118.0, r.y, (r.w - 122.0).max(0.0), r.h), 11.0);
            }
        }
        "windows_theme" => {
            let dark = data.quick.state.dark;
            let action = dark
                .filter(|_| !data.quick.busy)
                .map(|d| Msg::Quick(QuickMsg::Run(echo_core::quick::Command::Dark(!d))));
            let tip = data
                .quick
                .error
                .map(tr)
                .unwrap_or_else(|| tr(if dark.is_some() { "Windows Theme" } else { "Windows Theme unavailable" }));
            hit(ui, r, tr("Windows Theme"), tip, action, dark);
            if compact || variant == "icon" {
                lucide::draw(ui, if dark == Some(true) { Icon::Moon } else { Icon::Sun }, r, 18.0, t.icon);
            } else {
                let box_r = Rect::new(r.x + 2.0, r.y + (r.h - 30.0) / 2.0, r.w - 4.0, 30.0);
                ui.fill(box_r, 8.0, t.fill);
                ui.stroke(box_r, 8.0, 1.0, t.line);
                for (i, icon) in [Icon::Sun, Icon::Moon].into_iter().enumerate() {
                    let cell = Rect::new(
                        box_r.x + 2.0 + i as f32 * (box_r.w - 4.0) / 2.0,
                        box_r.y + 2.0,
                        (box_r.w - 4.0) / 2.0,
                        26.0,
                    );
                    let active = dark == Some(i == 1);
                    if active {
                        ui.fill(cell, 6.0, t.accent_bg);
                        ui.stroke(cell, 6.0, 1.0, t.accent_line_strong);
                    }
                    lucide::draw(ui, icon, cell, 16.0, if active { t.accent } else { t.text_dim });
                }
            }
        }
        "wifi" | "bluetooth" | "hotspot" | "airplane" | "quick_toggles" => {
            let ids: &[RadioChip] = match id {
                "wifi" => &[RadioChip::Wifi],
                "bluetooth" => &[RadioChip::Bluetooth],
                "hotspot" => &[RadioChip::Hotspot],
                "airplane" => &[RadioChip::Airplane],
                _ => &[RadioChip::Wifi, RadioChip::Bluetooth, RadioChip::Hotspot, RadioChip::Airplane],
            };
            let small = compact || variant == "compact";
            let weights: Vec<f32> = ids
                .iter()
                .map(|chip| if !small && matches!(chip, RadioChip::Wifi | RadioChip::Bluetooth) { 58.0 } else { 34.0 })
                .collect();
            let total: f32 = weights.iter().sum::<f32>() + 4.0 * ids.len().saturating_sub(1) as f32;
            let mut pos = 0.0;
            for (i, chip) in ids.iter().enumerate() {
                let length = if vertical { r.h } else { r.w };
                let cell = if vertical {
                    Rect::new(r.x, r.y + pos / total * length, r.w, weights[i] / total * length)
                } else {
                    Rect::new(r.x + pos / total * length, r.y, weights[i] / total * length, r.h)
                };
                ui.with_id(&i, |ui| radio(ui, data, *chip, cell, small, vertical));
                pos += weights[i] + 4.0;
            }
        }
        _ => return false,
    }
    true
}

fn radio(ui: &mut Ui<Msg>, data: &BarData, chip: RadioChip, r: Rect, compact: bool, vertical: bool) {
    let r = if vertical { r } else { Rect::new(r.x, r.y + (r.h - 32.0) / 2.0, r.w, 32.0) };
    let s = &data.quick.state;
    let t = ui.theme();
    let on = chip.state(s);
    let (name, icon, page) = match chip {
        RadioChip::Wifi => ("Wi-Fi", if on == Some(true) { Icon::Wifi } else { Icon::WifiOff }, Some(View::Wifi)),
        RadioChip::Bluetooth => {
            ("Bluetooth", if on == Some(true) { Icon::Bluetooth } else { Icon::BluetoothOff }, Some(View::Bluetooth))
        }
        RadioChip::Hotspot => ("Hotspot", Icon::RadioTower, None),
        RadioChip::Airplane => ("Airplane mode", Icon::Plane, None),
    };
    let tip = data.quick.error.map(tr).unwrap_or_else(|| {
        tr(if on.is_none() {
            "Unavailable"
        } else if on == Some(true) {
            "On"
        } else {
            "Off"
        })
    });
    let tip = format!("{}: {tip}", tr(name));
    let action = if compact && page.is_some() {
        page.map(Msg::RadioPage)
    } else if chip == RadioChip::Hotspot && on.is_none() {
        Some(Msg::Quick(QuickMsg::Settings("ms-settings:network-mobilehotspot")))
    } else {
        chip.toggle(s).filter(|_| !data.quick.busy).map(|c| Msg::Quick(QuickMsg::Run(c)))
    };
    let split = !compact && page.is_some();
    let main = if split { Rect::new(r.x, r.y, (r.w - 24.0).max(0.0), r.h) } else { r };
    ui.fill(r, 8.0, if on == Some(true) { t.accent_bg } else { t.fill });
    ui.stroke(r, 8.0, 1.0, if on == Some(true) { t.accent_line } else { t.line });
    hit(ui, main, tr(name), &tip, action, on);
    lucide::draw(
        ui,
        icon,
        main,
        18.0,
        if on == Some(true) {
            t.accent
        } else if on.is_none() {
            t.text_dim
        } else {
            t.icon
        },
    );
    if split && !vertical {
        let at = Rect::new(main.right(), r.y, 24.0, r.h);
        hit(
            ui,
            at,
            tr(if chip == RadioChip::Wifi { "Wi-Fi networks" } else { "Bluetooth devices" }),
            &tip,
            page.map(Msg::RadioPage),
            None,
        );
        ui.line(echo_ui::Point::new(at.x, at.y + 6.0), echo_ui::Point::new(at.x, at.bottom() - 6.0), 1.0, t.line);
        ui.glyph('\u{E70D}', at, t.icon);
    }
}

fn news_chip(ui: &mut Ui<Msg>, data: &BarData, r: Rect, compact: bool) {
    let t = ui.theme();
    let top = data.tools.news.as_ref().and_then(|n| n.articles.iter().find(|a| !a.title.is_empty()));
    let tip = echo_core::bar_tools::news_chip_tooltip(top);
    let id = ui.make_id(tr("News"));
    let mut spec = Spec::clickable(Role::Button, tr("News"), Msg::AskChat("/news".into()));
    spec.tooltip = Some(tip);
    let resp = ui.widget(id, r, spec);
    let pill = if compact { r } else { Rect::new(r.x, r.y + (r.h - 36.0).max(0.0) / 2.0, r.w, r.h.min(36.0)) };
    if resp.hovered || resp.pressed {
        ui.fill(pill, 10.0, t.fill_hover);
    }
    if resp.focus_visible {
        ui.stroke(pill, 10.0, 2.0, t.icon);
    }
    let Some(top) = top else {
        ui.draw_text(
            "—",
            r,
            &TextStyle::new(14.0, 400),
            t.text_faint,
            TextOpts { align: TextAlign::Center, ellipsis: false },
        );
        return;
    };
    let emoji_style = TextStyle::new(20.0, 400);
    if compact {
        ui.draw_text("\u{1f4f0}", r, &emoji_style, t.text, TextOpts { align: TextAlign::Center, ellipsis: false });
        return;
    }
    let pad = 8.0;
    let gap = 4.0;
    let inner_w = (r.w - 2.0 * pad).max(0.0);
    let emoji_w = (ui.measure("\u{1f4f0}", &emoji_style).x.ceil() + 1.0).min(inner_w);
    let title_style = TextStyle::new(14.0, 400);
    let title_cap = (inner_w - emoji_w - gap).clamp(0.0, 192.0);
    let title_w = (ui.measure(&top.title, &title_style).x.ceil() + 1.0).min(title_cap);
    let start_x = r.x + pad + ((inner_w - (emoji_w + gap + title_w)) / 2.0).max(0.0);
    ui.draw_text(
        "\u{1f4f0}",
        Rect::new(start_x, r.y, emoji_w, r.h),
        &emoji_style,
        t.text,
        TextOpts { align: TextAlign::Center, ellipsis: false },
    );
    if title_w > 0.0 {
        ui.draw_text(
            &top.title,
            Rect::new(start_x + emoji_w + gap, r.y, title_w, r.h),
            &title_style,
            t.text,
            TextOpts { align: TextAlign::Start, ellipsis: true },
        );
    }
}

fn downloads_chip(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let label = tr("Downloads");
    let tip =
        data.tools.downloads.files.first().map(|f| format!("{label} · {}", f.name)).unwrap_or_else(|| label.into());
    let open = data.actions.open == Some(PanelKind::Downloads);
    icon_chip(ui, r, "downloads", (label, &tip), Msg::Open(PanelKind::Downloads), Icon::Download, open);
}

fn trash(ui: &mut Ui<Msg>, r: Rect, full: bool, color: echo_ui::Color) {
    let at = Rect::new(r.center().x - 8.0, r.center().y - 7.0, 16.0, 15.0);
    ui.stroke(Rect::new(at.x + 2.0, at.y + 3.0, 12.0, 13.0), 2.0, 1.5, color);
    ui.line(echo_ui::Point::new(at.x, at.y + 2.0), echo_ui::Point::new(at.right(), at.y + 2.0), 1.5, color);
    ui.stroke(Rect::new(at.x + 5.0, at.y - 1.0, 6.0, 3.0), 1.0, 1.5, color);
    if full {
        for x in [6.0, 10.0] {
            ui.line(echo_ui::Point::new(at.x + x, at.y + 6.0), echo_ui::Point::new(at.x + x, at.y + 12.0), 1.5, color);
        }
    }
}

pub fn sample(data: &mut BarData) {
    data.quick = super::quick_view::sample();
    data.tools.recycle = RecycleState { items: 12, bytes: 14680064, available: true };
    let now_ms = 1_766_750_400_000_i64;
    let dl_file = |name: &str, mins_ago: i64, size: u64, kind: FileKind| DownloadFile {
        name: name.into(),
        path: format!(r"C:\Users\you\Downloads\{name}"),
        size,
        modified_ms: now_ms - mins_ago * 60_000,
        kind,
    };
    data.tools.downloads = DownloadsData {
        status: DownloadsStatus::Ready,
        folder: Some(r"C:\Users\you\Downloads".into()),
        now_ms,
        files: vec![
            dl_file("quarterly-report-2026-final.pdf", 4, 2_450_000, FileKind::Document),
            dl_file("budget-overview.xlsx", 28, 384_000, FileKind::Spreadsheet),
            dl_file("mountain-sunrise.png", 95, 4_120_000, FileKind::Image),
            dl_file("release-notes-draft.docx", 180, 92_400, FileKind::Document),
            dl_file("toolkit-archive.zip", 1_440, 18_700_000, FileKind::Archive),
        ],
    };
    data.tools.news = Some(NewsData {
        articles: vec![echo_core::widgets::NewsArticle {
            title: "Library robot returns every overdue book, its own included".into(),
            source: "Example Daily".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    data.tools.calculator.input.insert("145 * 12 / 4");
    let project = |name: &str, kind: &str| ProjectRow {
        name: name.into(),
        path: format!("D:\\Projects\\{name}"),
        kind: kind.into(),
    };
    data.tools.projects = [
        ("Website", "Node/TS"),
        ("Photo Sorter", "Rust"),
        ("Home Budget", "Python"),
        ("Recipe Book", "Go"),
        ("Notes", "Git"),
    ]
    .map(|(name, kind)| project(name, kind))
    .into();
    let ide =
        |slug: &str, name: &str| IdeFound { slug: slug.into(), name: name.into(), path: format!("C:\\{slug}.exe") };
    data.tools.card = ProjectsCard {
        loaded: true,
        recent: data.tools.projects[..3].to_vec(),
        ides: vec![
            ide("antigravity", "Antigravity"),
            ide("code", "Visual Studio Code"),
            ide("cursor", "Cursor"),
            ide("goland", "GoLand"),
        ],
        preferred: "antigravity".into(),
        flows: vec![FlowButton {
            alias: "dev".into(),
            name: "Start dev".into(),
            project_path: "D:\\Projects\\Website".into(),
        }],
        ..Default::default()
    };
}

/// Every variant, plus short and vertical bars, using only sample state.
pub fn render(path: &Path, theme: &echo_ui::Theme, scale: f32) -> Result<(), String> {
    use echo_core::settings::{BarEntry, BarLayout};
    use echo_ui::{Input, Session};
    let ids = [
        "news",
        "downloads",
        "recycle_bin",
        "windows_theme",
        "projects",
        "calculator",
        "ipcalc",
        "wifi",
        "bluetooth",
        "quick_toggles",
        "hotspot",
        "airplane",
    ];
    let mut data = BarData::default();
    sample(&mut data);
    let (w, h) = (1400.0, 420.0);
    let bytes = echo_gfx::render_png(
        w,
        h,
        scale,
        Some(echo_gfx::Color::rgba(theme.bar_bg.r, theme.bar_bg.g, theme.bar_bg.b, 1.0)),
        |p| {
            let mut canvas = super::canvas::PainterCanvas::new(p);
            for row in 0..3 {
                let small = row == 2;
                data.layout = BarLayout {
                    entries: ids
                        .iter()
                        .enumerate()
                        .map(|(i, id)| {
                            let variants = echo_core::settings::variants(id);
                            BarEntry {
                                id: (*id).into(),
                                r#type: "widget".into(),
                                at: (i == 0).then_some(0.0),
                                variant: variants
                                    .get(row.min(1))
                                    .or(variants.first())
                                    .copied()
                                    .unwrap_or_default()
                                    .into(),
                                ..Default::default()
                            }
                        })
                        .collect(),
                    ..Default::default()
                };
                let at = Rect::new(4.0, 8.0 + row as f32 * 56.0, if small { 680.0 } else { w - 8.0 }, 44.0);
                Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], at, |ui| {
                    super::view::bar(ui, &data, false, 0.0, 0.0);
                });
            }
            // One vertical bar per widget avoids scrolling past the sample's short canvas.
            for (i, id) in ids.iter().enumerate() {
                data.layout.entries =
                    vec![BarEntry { id: (*id).into(), r#type: "widget".into(), at: Some(0.0), ..Default::default() }];
                let at = Rect::new(12.0 + i as f32 * 120.0, 188.0, 48.0, 220.0);
                Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], at, |ui| {
                    super::view::bar(ui, &data, true, 0.0, 0.0);
                });
            }
            canvas.error.map_or(Ok(()), Err)
        },
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_variants_have_actions_in_both_orientations() {
        use echo_ui::{Input, RecordingCanvas, Session, Theme};
        for id in [
            "news",
            "downloads",
            "recycle_bin",
            "windows_theme",
            "projects",
            "calculator",
            "ipcalc",
            "wifi",
            "bluetooth",
            "quick_toggles",
            "hotspot",
            "airplane",
        ] {
            for variant in echo_core::settings::variants(id).iter().copied().chain(std::iter::once("")) {
                for vertical in [false, true] {
                    let mut data = BarData::default();
                    sample(&mut data);
                    let r = if vertical { Rect::new(0.0, 0.0, 48.0, 180.0) } else { Rect::new(0.0, 0.0, 280.0, 44.0) };
                    let mut session = Session::<Msg>::new();
                    let mut canvas = RecordingCanvas::new();
                    session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], r, |ui| {
                        assert!(draw(ui, &data, id, variant, r, vertical, vertical));
                    });
                    let hits = &session.frame().hits;
                    assert!(hits.iter().any(|h| h.action.is_some()), "{id} {variant} {vertical}");
                    assert!(hits.iter().all(|h| h.rect.w > 0.0 && h.rect.h > 0.0));
                    if id == "quick_toggles" {
                        assert_eq!(
                            hits.iter().filter(|h| h.action.is_some()).count(),
                            if vertical || variant == "compact" { 4 } else { 6 }
                        );
                    }
                    if id == "wifi" && (vertical || variant == "compact") {
                        assert!(hits.iter().any(|h| h.action == Some(Msg::RadioPage(View::Wifi))));
                    }
                }
            }
        }
    }
    #[test]
    fn tool_cards_type_and_expose_expected_actions() {
        use echo_ui::{Input, RecordingCanvas, Session, Theme};
        let mut popups = super::super::popups::Popups::default();
        let mut data = BarData::default();
        sample(&mut data);
        for kind in [PanelKind::Calculator, PanelKind::IpCalc, PanelKind::Projects] {
            let (w, h) = super::super::popups::size(kind, &data).unwrap();
            let mut session = Session::<Msg>::new();
            let mut canvas = RecordingCanvas::new();
            session.paint(
                &mut canvas,
                &Theme::dark(),
                1.0,
                &Input::default(),
                &[],
                Rect::new(0.0, 0.0, w as f32, h as f32),
                |ui| super::super::view::panel(ui, &data, kind),
            );
            let ids: std::collections::HashSet<_> = session.frame().hits.iter().map(|h| h.id).collect();
            assert_eq!(ids.len(), session.frame().hits.len(), "duplicate controls in {kind:?}");
            assert!(session.frame().hits.iter().any(|h| h.action == Some(Msg::Tool(ToolMsg::Close))));
        }
        popups.opened(PanelKind::Calculator, &mut data);
        for ch in "2+2".chars() {
            popups.typed(PanelKind::Calculator, ch, &mut data);
        }
        assert_eq!(data.tools.calculator.result().as_deref(), Some("4"));
        popups.opened(PanelKind::Calculator, &mut data);
        assert!(data.tools.calculator.input.text().is_empty());
    }
    #[test]
    fn bar_status_reply_is_discarded_after_quick_update_or_while_busy() {
        use echo_core::bar_tools::{BarQuickNeeds, BarQuickState};
        for (busy, updated, applied) in [(false, false, true), (true, false, false), (false, true, false)] {
            let mut tools = Tools::default();
            let mut data = BarData::default();
            data.quick.busy = busy;
            data.quick.state.dark = Some(false);
            let (tx, rx) = mpsc::channel();
            tools.status_rx = Some(rx);
            tx.send(BarQuickState {
                needs: BarQuickNeeds { dark: true, ..Default::default() },
                dark: Some(true),
                ..Default::default()
            })
            .unwrap();
            if updated {
                tools.quick_updated();
            }
            assert_eq!(tools.receive(Path::new("."), &mut data), applied);
            assert_eq!(data.quick.state.dark, Some(applied));
            assert!(tools.status_rx.is_none());
        }
    }
    #[test]
    fn hidden_bar_does_not_query_status() {
        let mut tools = Tools::default();
        let mut data = BarData::default();
        data.layout.entries = vec![echo_core::settings::BarEntry { id: "quick_toggles".into(), ..Default::default() }];
        tools.refresh(Path::new("unused"), &data, false);
        assert!(tools.status_rx.is_none());
        assert!(tools.last_status.is_none());
    }
    #[test]
    fn recycle_read_uses_port_without_opening() {
        struct Fake {
            opened: bool,
        }
        impl echo_platform::recycle_bin::RecycleBin for Fake {
            fn query(&mut self) -> echo_gfx::windows::core::Result<RecycleState> {
                Ok(RecycleState { items: 4, available: true, ..Default::default() })
            }
            fn open(&mut self) -> echo_gfx::windows::core::Result<()> {
                self.opened = true;
                Ok(())
            }
        }
        let mut fake = Fake { opened: false };
        assert_eq!(recycle_request(&mut fake, false).unwrap().items, 4);
        assert!(!fake.opened);
        assert_eq!(recycle_request(&mut fake, true).unwrap().items, 4);
        assert!(fake.opened);
    }
    #[test]
    fn ip_tool_messages_update_copied_key_preset_cidr_and_pages() {
        let mut tools = Tools::default();
        let mut data = BarData::default();
        let dir = Path::new(".");
        tools.apply(ToolMsg::IpCopy { key: "net", value: "192.168.1.0".into() }, dir, &mut data);
        assert!(data.tools.ip.is_copied("net"));
        assert!(!data.tools.ip.is_copied("bcast"));
        assert!(tools.next_wake().is_some());

        tools.apply(ToolMsg::IpCopy { key: "bcast", value: "192.168.1.255".into() }, dir, &mut data);
        assert!(!data.tools.ip.is_copied("net"));
        assert!(data.tools.ip.is_copied("bcast"));

        tools.copied_until = Some(Instant::now() - Duration::from_secs(1));
        assert!(tools.expire(&mut data));
        assert!(!data.tools.ip.is_copied("bcast"));

        tools.apply(ToolMsg::IpSetPreset("10.0.0.1", 16), dir, &mut data);
        assert_eq!(data.tools.ip.cidr, 16);
        assert_eq!(data.tools.ip.split_prefix, 18);
        assert_eq!(data.tools.ip.input.text(), "10.0.0.1");

        data.tools.ip.set_split_prefix(26);
        tools.apply(ToolMsg::IpSetPage(999), dir, &mut data);
        assert_eq!(data.tools.ip.page, 21);
        tools.apply(ToolMsg::SplitPage(-1), dir, &mut data);
        assert_eq!(data.tools.ip.page, 20);
    }
    #[test]
    fn news_chip_matches_old_layout_hover_and_empty_state() {
        use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};
        let r = Rect::new(0.0, 0.0, 260.0, 44.0);
        for theme in [Theme::dark(), Theme::light()] {
            let mut data = BarData::default();
            let mut session = Session::<Msg>::new();
            let mut canvas = RecordingCanvas::new();
            session.paint(&mut canvas, &theme, 1.0, &Input::default(), &[], r, |ui| {
                assert!(draw(ui, &data, "news", "", r, false, false));
            });
            assert_eq!(session.frame().hits[0].tooltip.as_deref(), Some("News unavailable"));
            assert!(canvas.ops.iter().any(|op| matches!(
                op,
                DrawOp::Text { text, color, .. } if text == "—" && *color == theme.text_faint
            )));

            data.tools.news = Some(NewsData {
                articles: vec![echo_core::widgets::NewsArticle {
                    title: "A very long headline that should be clamped to at most 192 logical pixels wide".into(),
                    source: "Echo Wire".into(),
                    ..Default::default()
                }],
                ..Default::default()
            });
            let mut rest = RecordingCanvas::new();
            session.run(&mut rest, &theme, 1.0, &Input::default(), r, |ui| {
                assert!(draw(ui, &data, "news", "", r, false, false));
            });
            assert_eq!(
                session.frame().hits[0].tooltip.as_deref(),
                Some("A very long headline that should be clamped to at most 192 logical pixels wide — Echo Wire")
            );
            assert!(!rest.ops.iter().any(|op| matches!(op, DrawOp::FillRRect { .. })));

            let mut hovered = RecordingCanvas::new();
            session.run(&mut hovered, &theme, 1.0, &Input::at(r.center()), r, |ui| {
                assert!(draw(ui, &data, "news", "", r, false, false));
            });
            assert!(hovered.ops.iter().any(|op| matches!(
                op,
                DrawOp::FillRRect { color, .. } if *color == theme.fill_hover
            )));

            let emoji = rest
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Text { text, rect, style, .. } if text == "\u{1f4f0}" => Some((*rect, *style)),
                    _ => None,
                })
                .expect("emoji op");
            let title = rest
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Text { text, rect, style, opts, .. } if text.starts_with("A very long") => {
                        Some((*rect, *style, *opts))
                    }
                    _ => None,
                })
                .expect("title op");
            assert_eq!(emoji.1.size, 20.0);
            assert_eq!(title.1.size, 14.0);
            assert_eq!(title.2.align, TextAlign::Start);
            assert!(title.2.ellipsis);
            assert!(title.0.w <= 192.0);
            assert!((title.0.x - emoji.0.right() - 4.0).abs() < 0.01);
        }
    }
    #[test]
    fn downloads_chip_is_icon_only_and_keeps_tooltip_and_popup_action() {
        use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};
        let mut data = BarData::default();
        sample(&mut data);
        for (r, compact, vertical) in [
            (Rect::new(0.0, 0.0, 36.0, 44.0), false, false),
            (Rect::new(0.0, 0.0, 280.0, 44.0), false, false),
            (Rect::new(0.0, 0.0, 36.0, 44.0), true, false),
            (Rect::new(0.0, 0.0, 48.0, 36.0), true, true),
        ] {
            let mut session = Session::<Msg>::new();
            let mut canvas = RecordingCanvas::new();
            session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], r, |ui| {
                assert!(draw(ui, &data, "downloads", "", r, compact, vertical));
            });
            assert!(!canvas.ops.iter().any(|op| matches!(op, DrawOp::Text { .. })));
            let hit = &session.frame().hits[0];
            assert_eq!(hit.action, Some(Msg::Open(PanelKind::Downloads)));
            assert_eq!(hit.tooltip.as_deref(), Some("Downloads · quarterly-report-2026-final.pdf"));
        }
    }
}
