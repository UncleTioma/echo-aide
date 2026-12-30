//! File search popup of the search widget, over the shared file index.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use echo_core::{i18n::tr, textbox::TextBox};
use echo_platform::uiloop::{self, Event};
use echo_platform::warn;
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

use super::{field, ghost, lucide, text, tool_header, BarData, Icon, Msg};

const WIDTH: i32 = 560;
/// Result rows that fit without scrolling.
const ROWS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHitRow {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct FileSearchState {
    pub query: TextBox,
    pub searching: bool,
    pub results: Vec<FileHitRow>,
    pub error: Option<String>,
    /// Number of the newest request; older replies are ignored.
    pub generation: u64,
}

impl FileSearchState {
    pub fn reset(&mut self) {
        *self = Self { generation: self.generation + 1, ..Self::default() };
    }

    /// Marks the query as sent and returns the request number.
    fn ask(&mut self) -> Option<u64> {
        self.generation += 1;
        self.results.clear();
        self.error = None;
        self.searching = !self.query.text().trim().is_empty();
        self.searching.then_some(self.generation)
    }

    fn answer(&mut self, generation: u64, reply: Result<Vec<FileHitRow>, String>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.searching = false;
        match reply {
            Ok(results) => self.results = results,
            Err(e) => self.error = Some(e),
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileSearchMsg {
    Close,
    Open(usize),
    Reveal(usize),
}

type Reply = (u64, Result<Vec<FileHitRow>, String>);

struct Worker {
    tx: Sender<(u64, String)>,
    rx: Receiver<Reply>,
}

fn start(dir: PathBuf) -> std::io::Result<Worker> {
    let (tx, requests) = mpsc::channel::<(u64, String)>();
    let (replies, rx) = mpsc::channel();
    std::thread::Builder::new().name("echo-bar-filesearch".into()).spawn(move || {
        let service = crate::shell::widgets::file_index(&dir);
        // The index is dropped after ten minutes without a search.
        while let Some(mut request) = echo_platform::scan::files::next_request(&requests, Some(&service)) {
            while let Ok(newer) = requests.try_recv() {
                request = newer;
            }
            let (generation, query) = request;
            let mut found = service.search(&[query.trim()]);
            if found.is_none() && service.is_scanning() {
                service.wait();
                found = service.search(&[query.trim()]);
            }
            let reply = found
                .map(|hits| hits.into_iter().take(ROWS).map(|f| FileHitRow { name: f.name, path: f.path }).collect())
                .ok_or_else(|| tr("The file index is not ready.").to_string());
            if replies.send((generation, reply)).is_err() {
                break;
            }
            uiloop::post(Event::WorkerReady);
        }
    })?;
    Ok(Worker { tx, rx })
}

/// The search thread, started by the first typed character.
#[derive(Default)]
pub struct Searcher(Option<Worker>);

impl Searcher {
    pub fn query(&mut self, data: &mut BarData, dir: &Path) {
        let Some(generation) = data.file_search.ask() else { return };
        if self.0.is_none() {
            self.0 = start(dir.to_path_buf()).map_err(|e| warn!("file search worker: {e}")).ok();
        }
        if let Some(worker) = &self.0 {
            // A dead worker shows as "Searching" until the popup is reopened.
            let _ = worker.tx.send((generation, data.file_search.query.text().to_string()));
        }
    }

    pub fn receive(&mut self, data: &mut BarData) -> bool {
        let Some(worker) = &self.0 else { return false };
        worker
            .rx
            .try_iter()
            .fold(false, |changed, (generation, reply)| data.file_search.answer(generation, reply) | changed)
    }
}

pub fn apply(msg: &FileSearchMsg, data: &mut BarData) {
    let (i, reveal) = match *msg {
        FileSearchMsg::Open(i) => (i, false),
        FileSearchMsg::Reveal(i) => (i, true),
        FileSearchMsg::Close => return,
    };
    let Some(hit) = data.file_search.results.get(i) else { return };
    if std::env::var_os("ECHO_TEST").is_some() {
        return;
    }
    let done = if reveal {
        echo_platform::launcher::reveal(&hit.path).map_err(|e| e.to_string())
    } else {
        echo_platform::launcher::open(&hit.path, "", None, false).map_err(|e| e.to_string())
    };
    if let Err(e) = done {
        warn!("file search: {e}");
        data.file_search.error = Some(e);
    }
}

/// Height under the field: nothing, a message line or the rows.
fn below(s: &FileSearchState) -> i32 {
    if s.query.text().trim().is_empty() {
        0
    } else if s.error.is_some() || s.results.is_empty() {
        40
    } else {
        s.results.len().min(ROWS) as i32 * 48 - 6
    }
}

pub fn size(data: &BarData) -> (i32, i32) {
    (WIDTH, 130 + below(&data.file_search))
}

pub fn search_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let s = &data.file_search;
    let body = tool_header(ui, r, Icon::Search, tr("File Search"), Msg::FileSearch(FileSearchMsg::Close));
    let input = Rect::new(body.x + 17.0, body.y + 16.0, body.w - 34.0, 33.5);
    let light = t.kind == ThemeKind::Light;
    ui.fill(input, 12.0, if light { t.input_bg } else { Color::rgba(0.0, 0.0, 0.0, 0.4) });
    ui.stroke(input, 12.0, 1.0, Color::hex(0x0ea5e9, 0.5));
    lucide::draw(ui, Icon::Search, Rect::new(input.x + 12.0, input.y + 10.0, 16.0, 16.0), 16.0, t.text_dim);
    let inner = Rect::new(input.x + 36.0, input.y, input.w - 48.0, input.h);
    let style = TextStyle { size: 12.0, weight: 400, mono: true };
    let hint = tr("Enter file name (e.g., main.go or report.pdf)...");
    field(ui, inner, tr("File name"), &s.query, hint, style);

    if s.query.text().trim().is_empty() {
        return;
    }
    let area = Rect::new(input.x, input.bottom() + 12.0, input.w, below(s) as f32);
    let message = match (&s.error, s.searching) {
        (Some(e), _) => Some((e.as_str(), t.danger)),
        (None, true) => Some((tr("Searching files..."), t.text_dim)),
        (None, false) if s.results.is_empty() => Some((tr("Nothing found"), t.text_dim)),
        _ => None,
    };
    if let Some((message, color)) = message {
        text(ui, message, area, 12.0, 400, color, TextAlign::Center);
        return;
    }
    for (i, f) in s.results.iter().take(ROWS).enumerate() {
        let row = Rect::new(area.x, area.y + i as f32 * 48.0, area.w, 42.0);
        ui.with_id(&("file", i), |ui| hit_row(ui, row, f, i));
    }
}

fn hit_row(ui: &mut Ui<Msg>, row: Rect, f: &FileHitRow, i: usize) {
    let t = ui.theme();
    ui.fill(row, 12.0, t.fill);
    let reveal = Rect::new(row.right() - 34.0, row.y + 8.0, 26.0, 26.0);
    let open = Rect::new(reveal.x - 62.0, row.y + 9.0, 58.0, 24.0);
    let width = open.x - row.x - 18.0;
    text(ui, &f.name, Rect::new(row.x + 10.0, row.y + 5.0, width, 16.0), 12.0, 600, t.text, TextAlign::Start);
    let mono = TextStyle { size: 10.0, weight: 400, mono: true };
    let path = Rect::new(row.x + 10.0, row.y + 23.0, width, 14.0);
    ui.draw_text(&f.path, path, &mono, t.text_dim, TextOpts { align: TextAlign::Start, ellipsis: true });

    let id = ui.make_id("open");
    let spec = Spec::clickable(Role::Button, tr("Open"), Msg::FileSearch(FileSearchMsg::Open(i)));
    let resp = ui.widget(id, open, spec);
    if resp.hovered || resp.focus_visible {
        ui.fill(open, 6.0, Color::hex(0x0ea5e9, 0.2));
    }
    text(ui, tr("Open"), open, 11.0, 600, Color::hex(0x38bdf8, 1.0), TextAlign::Center);
    let hovered = ghost(ui, "reveal", reveal, tr("Show in Explorer"), Msg::FileSearch(FileSearchMsg::Reveal(i)));
    lucide::draw(ui, Icon::FolderOpen, reveal, 14.0, if hovered { t.text } else { t.text_dim });
}
