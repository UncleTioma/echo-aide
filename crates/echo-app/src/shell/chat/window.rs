//! The chat's window: messages in, pictures out. One `Chat` lives while the window is open
//! or an answer is still arriving.

use super::{
    capture,
    conversation::{Conversation, Todo},
    documents,
    measure::{visible_ops, MeasureCanvas, Widths},
    provider, style,
    view::{self, ChatData, ChatView, Msg},
};
use super::{drawer::PanelTab, history, tabs, tabs::PanelMsg};
use crate::shell::damage::{Drawn, Repaint};
use crate::shell::perf;
use crate::shell::recordings::RecordingsPage;
use crate::shell::row_icons::Look;
use crate::shell::scroll_layer::{self, ScrollLayer};
use crate::shell::spotlight_worker::{Operation, Request as Search, Worker};
use crate::shell::widgets::{self, Runner, SideTab, TimerRequest};

#[path = "blur.rs"]
mod blur;
#[path = "hub_runtime.rs"]
mod hub_runtime;
#[path = "panel_actions.rs"]
mod panel_actions;
#[path = "screen_actions.rs"]
mod screen_actions;
use crate::shell::{
    alias_form_view::{AliasEffect, AliasesPanel},
    alias_worker::{self, AliasHost},
    host::{self, Page},
    settings_ui::{Effect, SettingsPage},
    slash_exec::{self, ActionExec},
};
use echo_core::{
    alias_form::FormMode,
    blur_hide::BlurHide,
    chat::{
        attach::{is_image_attachment, PlaceholderRotator, PLACEHOLDER_ROTATE_MS},
        export::Request,
        prompts::PromptHistory,
        suggest::{sections, Suggestions},
        window::{accept_attachment, grow_origin, mime_for, open_size, placement, Reject, MAX_ATTACHMENT_BYTES},
        FileAttachment,
    },
    i18n::{language, tr, Language},
    keys::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN},
    projects::AliasStore,
    screen_side,
    settings::Settings,
    settings_store,
    slash::{RecordAction, ScreenMode, Surface as SlashSurface},
    spotlight::{Intent, Row},
    widgets::{Cmd, Load, Widget},
};
use echo_gfx::{
    windows::{
        core::{w, Interface, Result, HSTRING},
        Foundation::TimeSpan,
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::{Dwm::DwmFlush, Gdi::ScreenToClient},
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Input::{Ime::*, KeyboardAndMouse::*},
                WindowsAndMessaging::*,
            },
        },
        UI::Composition::{SpriteVisual, Visual},
    },
    Gfx, Surface, WindowTarget,
};
use echo_platform::{
    drop_target::{self, DropEvent, DropTarget},
    monitors::Monitor,
    uiloop::{self, Event},
    warn,
};
use echo_ui::{
    Button, Cursor, ImageId, Input, Key, KeyPress, Mods, Point, RecordingCanvas, Rect, Session, Theme, WidgetId,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_numerics::{Vector2, Vector3};

const FRAME: Duration = Duration::from_millis(16);
/// The model menu's spinner, while a check runs.
const SPIN_FRAME: Duration = Duration::from_millis(33);
const PLACEHOLDER_INTERVAL: Duration = Duration::from_millis(PLACEHOLDER_ROTATE_MS);
const FIRST_THUMB_IMAGE: u32 = 0x8200_0000;
const MIN_SIZE: (f32, f32) = (480.0, 420.0);

enum WindowEvent {
    /// A raw key for a hotkey field: virtual key and `MOD_*` bits.
    Capture(u16, u8),
    /// Pointer in physical client px.
    Input(Input),
    Resize,
    /// The user let go of an edge.
    Resized,
    Dpi(u32, RECT),
    Drop(DropEvent),
    Paste,
    Close,
    /// The window became the active one.
    Activated,
    /// `Apps` or `Shift+F10`.
    ContextMenu,
    /// Right button released, in physical client px.
    Menu(Point),
}

thread_local! {
    static EVENTS: RefCell<VecDeque<WindowEvent>> = const { RefCell::new(VecDeque::new()) };
    static SURROGATE: Cell<Option<u16>> = const { Cell::new(None) };
    static CURSOR: Cell<Cursor> = const { Cell::new(Cursor::Arrow) };
    /// Header area that moves the window, and the DPI scale, both for hit testing.
    /// Controls inside the drag zone: clicks on them are not a window move.
    static HOLES: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
    /// A settings hotkey field waits for keys.
    static CAPTURING: Cell<bool> = const { Cell::new(false) };
    static DRAG_ZONE: Cell<(RECT, f32)> = const { Cell::new((RECT { left: 0, top: 0, right: 0, bottom: 0 }, 1.0)) };
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    /// Inside Windows' move-or-resize loop.
    static SIZING: Cell<bool> = const { Cell::new(false) };
    /// An edge was dragged in that loop; moving and snapping do not count.
    static EDGE_DRAGGED: Cell<bool> = const { Cell::new(false) };
    /// Outlives the window, which goes when the chat hides.
    static PROMPTS: RefCell<PromptHistory> = RefCell::default();
}

fn post(event: WindowEvent) {
    EVENTS.with(|q| q.borrow_mut().push_back(event));
    uiloop::post(Event::WorkerReady);
}

fn key_down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: reads this thread's key state only.
    unsafe { GetKeyState(i32::from(vk.0)) < 0 }
}

fn mods() -> Mods {
    Mods { shift: key_down(VK_SHIFT), ctrl: key_down(VK_CONTROL), alt: key_down(VK_MENU) }
}

fn mod_bits() -> u8 {
    [(VK_LWIN, MOD_WIN), (VK_RWIN, MOD_WIN), (VK_CONTROL, MOD_CTRL), (VK_MENU, MOD_ALT), (VK_SHIFT, MOD_SHIFT)]
        .into_iter()
        .filter(|&(vk, _)| key_down(vk))
        .fold(0, |bits, (_, m)| bits | m)
}

fn lparam_point(lp: LPARAM) -> (i32, i32) {
    (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16))
}

fn ime(hwnd: HWND, lp: LPARAM) {
    // SAFETY: the context is borrowed from this window and released before returning.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.0.is_null() {
            return;
        }
        let mut input = Input::default();
        for flag in [GCS_RESULTSTR, GCS_COMPSTR] {
            if lp.0 as u32 & flag.0 == 0 {
                continue;
            }
            let bytes = ImmGetCompositionStringW(context, flag, None, 0);
            if !(0..=65536).contains(&bytes) {
                continue;
            }
            let mut buffer = vec![0u16; bytes as usize / 2];
            let read = ImmGetCompositionStringW(context, flag, Some(buffer.as_mut_ptr().cast()), bytes as u32);
            if read < 0 {
                continue;
            }
            buffer.truncate(read as usize / 2);
            let text = String::from_utf16_lossy(&buffer);
            input.ime.push(if flag == GCS_RESULTSTR {
                echo_ui::Ime::Commit(text)
            } else {
                let cursor = ImmGetCompositionStringW(context, GCS_CURSORPOS, None, 0).max(0) as usize;
                echo_ui::Ime::Update { cursor: echo_core::textbox::utf16_to_char(&text, cursor), text }
            });
        }
        if lp.0 == 0 {
            input.ime.push(echo_ui::Ime::Cancel);
        }
        let _ = ImmReleaseContext(hwnd, context);
        post(WindowEvent::Input(input));
    }
}

fn hit_test(hwnd: HWND, lp: LPARAM) -> LRESULT {
    let (x, y) = lparam_point(lp);
    let mut p = POINT { x, y };
    let mut client = RECT::default();
    // SAFETY: valid out pointers for our own window.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut p);
        let _ = GetClientRect(hwnd, &mut client);
    }
    let (zone, scale) = DRAG_ZONE.with(Cell::get);
    let edge = (6.0 * scale) as i32;
    let (left, right) = (p.x < edge, p.x >= client.right - edge);
    let (top, bottom) = (p.y < edge, p.y >= client.bottom - edge);
    let code = match (left, right, top, bottom) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (.., true) => HTBOTTOM,
        _ if HOLES.with_borrow(|holes| host::drags(p, &zone, holes)) => HTCAPTION,
        _ => HTCLIENT,
    };
    LRESULT(code as isize)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // The whole window is client area.
        WM_NCCALCSIZE if wp.0 != 0 => return LRESULT(0),
        WM_NCHITTEST => return hit_test(hwnd, lp),
        WM_GETOBJECT => {
            if let Some(result) = crate::shell::uia::get_object(hwnd, wp, lp) {
                return result;
            }
        }
        WM_DESTROY => crate::shell::uia::remove(hwnd),
        WM_GETMINMAXINFO => {
            let scale = DRAG_ZONE.with(Cell::get).1;
            // SAFETY: for this message lParam points to a MINMAXINFO we may edit.
            let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize = POINT { x: (MIN_SIZE.0 * scale) as i32, y: (MIN_SIZE.1 * scale) as i32 };
            return LRESULT(0);
        }
        WM_ENTERSIZEMOVE => SIZING.set(true),
        WM_SIZING => EDGE_DRAGGED.set(true),
        WM_EXITSIZEMOVE => {
            SIZING.set(false);
            if EDGE_DRAGGED.take() {
                post(WindowEvent::Resized);
            }
        }
        WM_SIZE => {
            post(WindowEvent::Resize);
            // The loop gets no turn until the mouse is let go: paint the new size now.
            if SIZING.get() {
                uiloop::pump();
            }
        }
        WM_ACTIVATE if wp.0 & 0xffff != 0 => post(WindowEvent::Activated),
        // Only wakes the loop: `follow_focus` looks who is in front.
        WM_ACTIVATE => uiloop::post(Event::WorkerReady),
        WM_DPICHANGED => {
            // SAFETY: lParam is the suggested window rect for this message.
            let rect = unsafe { *(lp.0 as *const RECT) };
            post(WindowEvent::Dpi((wp.0 & 0xffff) as u32, rect));
            return LRESULT(0);
        }
        WM_CLOSE => {
            post(WindowEvent::Close);
            return LRESULT(0);
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            let id = match CURSOR.with(Cell::get) {
                Cursor::IBeam => IDC_IBEAM,
                Cursor::Hand => IDC_HAND,
                _ => IDC_ARROW,
            };
            // SAFETY: loads and sets a shared system cursor.
            unsafe {
                if let Ok(cursor) = LoadCursorW(None, id) {
                    SetCursor(Some(cursor));
                    return LRESULT(1);
                }
            }
        }
        WM_IME_STARTCOMPOSITION => {
            post(WindowEvent::Input(
                Input::default().with_ime(echo_ui::Ime::Update { text: String::new(), cursor: 0 }),
            ));
            return LRESULT(0);
        }
        WM_IME_COMPOSITION => {
            ime(hwnd, lp);
            return LRESULT(0);
        }
        WM_IME_ENDCOMPOSITION => {
            post(WindowEvent::Input(Input::default().with_ime(echo_ui::Ime::Cancel)));
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if CAPTURING.with(Cell::get) => {
            post(WindowEvent::Capture(wp.0 as u16, mod_bits()));
            return LRESULT(0);
        }
        WM_CHAR | WM_SYSCHAR if CAPTURING.with(Cell::get) => return LRESULT(0),
        WM_KEYDOWN | WM_SYSKEYDOWN if wp.0 == 0x5d || (wp.0 == 0x79 && key_down(VK_SHIFT)) => {
            post(WindowEvent::ContextMenu);
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let key = match VIRTUAL_KEY(wp.0 as u16) {
                VK_ESCAPE => Some(Key::Escape),
                VK_TAB => Some(Key::Tab),
                VK_RETURN => Some(Key::Enter),
                VK_UP => Some(Key::Up),
                VK_DOWN => Some(Key::Down),
                VK_LEFT => Some(Key::Left),
                VK_RIGHT => Some(Key::Right),
                VK_HOME => Some(Key::Home),
                VK_END => Some(Key::End),
                VK_BACK => Some(Key::Backspace),
                VK_DELETE => Some(Key::Delete),
                VK_PRIOR => Some(Key::PageUp),
                VK_NEXT => Some(Key::PageDown),
                VIRTUAL_KEY(k @ 0x41..=0x5a) => char::from_u32(u32::from(k)).map(Key::Char),
                _ => None,
            };
            if let Some(key) = key {
                let mods = mods();
                if key == Key::Char('V') && mods.ctrl {
                    post(WindowEvent::Paste);
                } else {
                    post(WindowEvent::Input(Input::default().with_key(KeyPress { key, mods })));
                }
            }
            return LRESULT(0);
        }
        // Alt+arrows open the companion panel.
        WM_SYSKEYDOWN if matches!(VIRTUAL_KEY(wp.0 as u16), VK_LEFT | VK_RIGHT) => {
            let key = if VIRTUAL_KEY(wp.0 as u16) == VK_LEFT { Key::Left } else { Key::Right };
            post(WindowEvent::Input(Input::default().with_key(KeyPress { key, mods: mods() })));
            return LRESULT(0);
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            if (0xd800..=0xdbff).contains(&unit) {
                SURROGATE.with(|s| s.set(Some(unit)));
                return LRESULT(0);
            }
            let units = SURROGATE.with(Cell::take).map_or_else(|| vec![unit], |high| vec![high, unit]);
            let text = String::from_utf16_lossy(&units);
            if !text.chars().any(char::is_control) {
                post(WindowEvent::Input(Input::default().with_text(&text)));
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let (x, y) = lparam_point(lp);
            let input = Input::at(Point::new(x as f32, y as f32));
            let input = match msg {
                WM_LBUTTONDOWN => {
                    // SAFETY: captures the mouse for our own window until the release.
                    unsafe { SetCapture(hwnd) };
                    input.press(Button::Left)
                }
                WM_LBUTTONUP => {
                    // SAFETY: releases this thread's capture.
                    let _ = unsafe { ReleaseCapture() };
                    input.release(Button::Left)
                }
                _ if wp.0 & 1 != 0 => input.hold(Button::Left),
                _ => input,
            };
            if !TRACKING.with(|t| t.replace(true)) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: a fully initialized request for our window.
                let _ = unsafe { TrackMouseEvent(&mut track) };
            }
            post(WindowEvent::Input(input));
        }
        WM_RBUTTONUP => {
            let (x, y) = lparam_point(lp);
            post(WindowEvent::Menu(Point::new(x as f32, y as f32)));
            return LRESULT(0);
        }
        // WM_MOUSELEAVE
        0x02a3 => {
            TRACKING.with(|t| t.set(false));
            post(WindowEvent::Input(Input::default()));
        }
        WM_MOUSEWHEEL => {
            let (x, y) = lparam_point(lp);
            let mut p = POINT { x, y };
            // SAFETY: wheel coordinates are screen ones; converts them for our window.
            let _ = unsafe { ScreenToClient(hwnd, &mut p) };
            post(WindowEvent::Input(
                Input::at(Point::new(p.x as f32, p.y as f32)).with_wheel(0.0, crate::shell::host::wheel_notches(wp.0)),
            ));
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: forwards messages not consumed above to the standard window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A provider's model ids, or why they cannot be had.
type ModelList = std::result::Result<Vec<String>, String>;

/// What the worker behind the model menu says.
enum Listed {
    /// Models that answered while the rest are checked.
    SoFar(Vec<String>),
    All(ModelList),
}

/// The worker's end of the line. Lost to a panic, it still wakes the window.
struct ModelReply(Option<Sender<Listed>>);

impl ModelReply {
    fn send(&self, listed: Listed) {
        if let Some(tx) = &self.0 {
            let _ = tx.send(listed);
            uiloop::post(Event::WorkerReady);
        }
    }
}

impl Drop for ModelReply {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // Closed first, so that the window finds the line dead.
            self.0 = None;
            uiloop::post(Event::WorkerReady);
        }
    }
}

/// Widgets alive in this run and the work behind them.
struct Widgets {
    live: HashMap<String, Widget>,
    /// Chat of each widget that lives in a message.
    sessions: HashMap<String, String>,
    runner: Runner,
}

impl Widgets {
    fn new(dir: &Path) -> Self {
        Self { live: HashMap::new(), sessions: HashMap::new(), runner: Runner::reloading(dir) }
    }

    fn save(&self, conversation: &mut Conversation, id: &str) {
        if let (Some(session), Some(widget)) = (self.sessions.get(id), self.live.get(id)) {
            if let Err(e) = conversation.save_widget(session, id, widget) {
                warn!("chat: widget: {e}");
            }
        }
    }

    fn poll_updates(&mut self, conversation: &mut Conversation) -> bool {
        let mut changed = Vec::new();
        for (id, update) in self.runner.poll() {
            if let Some(widget) = self.live.get_mut(&id) {
                widget.apply(update);
                if !changed.contains(&id) {
                    changed.push(id);
                }
            }
        }
        changed.iter().for_each(|id| self.save(conversation, id));
        !changed.is_empty()
    }

    fn press(
        &mut self,
        id: &str,
        cmd: &Cmd,
        conversation: &mut Conversation,
        news_states: &mut HashMap<String, super::news::NewsViewState>,
    ) {
        // A widget saved in an earlier run comes alive on its first button.
        if !self.live.contains_key(id) {
            let saved = conversation.messages().find(|m| m.id == id);
            let Some(mut widget) = saved.and_then(|m| serde_json::from_str::<Widget>(&m.content).ok()) else {
                return;
            };
            widget.settle();
            self.sessions.insert(id.to_owned(), conversation.current().to_owned());
            self.live.insert(id.to_owned(), widget);
        }
        if matches!(cmd, Cmd::NewsTopic(_) | Cmd::Refresh) {
            if let Some(state) = news_states.get_mut(id) {
                state.scroll.scroll_to(0.0);
            }
        }
        let Some(widget) = self.live.get_mut(id) else { return };
        if let Some(effect) = widget.press(cmd, widgets::now_ms()) {
            self.runner.perform(id, effect);
        }
        self.save(conversation, id);
    }
}

fn data<'a>(
    conversation: &'a Conversation,
    widgets: &'a HashMap<String, Widget>,
    attachments: &'a [FileAttachment],
    now: i128,
    zone: i64,
) -> ChatData<'a> {
    ChatData {
        widgets,
        messages: conversation.messages().collect(),
        headers: &conversation.headers,
        current: conversation.current(),
        revision: conversation.revision,
        streaming: conversation.is_streaming(),
        can_continue: conversation.can_continue(),
        provider: conversation.answering(),
        model: provider::model_of(&conversation.settings, conversation.answering()),
        attachments,
        now,
        zone_secs: zone,
    }
}

/// UTC now in the store's units, and how far the local zone is from it.
fn clock() -> (i128, i64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i128);
    let (h, m, _, _) = uiloop::local_time();
    let utc_min = (now / 60_000_000_000).rem_euclid(1440) as i64;
    let diff = (i64::from(h) * 60 + i64::from(m) - utc_min + 720).rem_euclid(1440) - 720;
    // Zones are multiples of a quarter hour.
    (now, (diff + 7).div_euclid(15) * 15 * 60)
}

fn animations_enabled() -> bool {
    let mut on = 1i32;
    // SAFETY: the parameter writes one BOOL into `on`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_err() || on != 0
}

pub struct Chat {
    /// Left by a closed settings panel for the app.
    effects: Vec<Effect>,
    update: echo_core::update::desk::Status,
    surface: Option<Surface>,
    visual: SpriteVisual,
    target: WindowTarget,
    _drop: Option<DropTarget>,
    hwnd: HWND,
    conversation: Conversation,
    view: ChatView,
    widgets: Widgets,
    alias_host: AliasHost,
    alias_images: HashMap<ImageId, echo_gfx::Image>,
    next_alias_image: u32,
    thumb_images: HashMap<ImageId, echo_gfx::Image>,
    next_thumb_image: u32,
    dir: PathBuf,
    /// When a running stopwatch or timer is drawn next.
    tick_at: Option<Instant>,
    placeholder_at: Option<Instant>,
    /// Control with a tooltip under the pointer, whether it shows, and the one wake that changes that.
    tip: (Option<WidgetId>, bool),
    tip_at: Option<Instant>,
    map_host: crate::shell::widgets::map::MapHost,
    map_images: HashMap<ImageId, echo_gfx::Image>,
    hub_player_worker: crate::shell::player_picker::PlayerWorker,
    sudoku_next_tick: Option<Instant>,
    /// A running `/screen` or `/ocr`, and the words that came with it.
    capturing: Option<(Receiver<std::result::Result<FileAttachment, String>>, String)>,
    /// The "Screen" tab's capture or recognition, and its preview picture.
    screen_job: Option<Receiver<screen_actions::ScreenDone>>,
    screen_image: Option<(ImageId, echo_gfx::Image)>,
    next_screen_image: u32,
    record_action: Option<(RecordAction, String)>,
    /// The history row that asked for the recordings panel.
    wanted_recording: Option<String>,
    session: Session<Msg>,
    /// Search behind the suggestions; started by the first typed character.
    search: Option<Worker>,
    /// What the icons of the suggestions are loaded for.
    look: Look,
    /// The text last searched for, the request's number and the answered one.
    queried: String,
    asked: u64,
    answered: u64,
    /// The provider being asked for its models, and the answer.
    listing: Option<(String, Receiver<Listed>)>,
    /// A running file dialog.
    picking: Option<Receiver<Vec<PathBuf>>>,
    attachments: Vec<FileAttachment>,
    widths: Widths,
    drawn: Drawn,
    /// The settings body, while it is open.
    scroller: Option<ScrollLayer>,
    hub_layers: Option<super::hub_layers::Cards>,
    /// When the last frame was drawn: pointer messages queued since may wait for the next one.
    drawn_at: Instant,
    editor_id: Option<WidgetId>,
    /// The caret is on the first / last row of the field.
    caret_edges: (bool, bool),
    pointer: Option<Point>,
    scale: f32,
    language: Language,
    visible: bool,
    blur: BlurHide,
    dirty: bool,
    started: Instant,
    last_frame: Instant,
}

impl Chat {
    pub fn new(gfx: &Gfx, dir: &Path, settings: Settings, draft: &str) -> Result<Chat> {
        let mut conversation = Conversation::open(dir, settings.clone(), provider::system_factory()).map_err(|e| {
            warn!("chat: cannot open the history: {e}");
            echo_gfx::windows::core::Error::from_thread()
        })?;
        conversation.apps = super::brain::system_apps();
        conversation.projects = super::brain::system_projects();
        // SAFETY: static class and a top-level window owned and destroyed on this thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                hIcon: crate::shell::host::app_icon(instance.into()),
                lpszClassName: w!("Echo.Chat"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                w!("Echo.Chat"),
                w!("Echo"),
                WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX,
                0,
                0,
                view::WIDTH as i32,
                view::HEIGHT as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        host::round_corners(hwnd);
        let target = WindowTarget::new(gfx, hwnd, false)?;
        let visual = gfx.compositor().CreateSpriteVisual()?;
        target.root().Children()?.InsertAtTop(&visual)?;
        let drop = drop_target::register(hwnd, Box::new(|e| post(WindowEvent::Drop(e))))
            .map_err(|e| warn!("chat: drag and drop: {e}"))
            .ok();
        let mut view = ChatView::default();
        let (now, zone) = clock();
        view.sudoku =
            crate::shell::widgets::sudoku::load(dir, echo_core::hub::local_date((now / 1_000_000_000) as i64 + zone).0);
        if let Some(location) = &settings.map_location {
            view.map.core.apply_location(location.clone());
            view.map.core.query = location.display_name.clone();
            view.map.search = echo_core::textbox::TextBox::from_text(&location.display_name);
        }
        view.editor = echo_ui::EditorState::from_text(draft);
        view.panel.configure(&settings);
        view.hub.configure(&settings);
        Ok(Chat {
            search: None,
            look: Look { px: 24, dark: true },
            queried: String::new(),
            asked: 0,
            answered: 0,
            picking: None,
            listing: None,
            effects: Vec::new(),
            update: crate::shell::updater::status(),
            surface: None,
            visual,
            target,
            _drop: drop,
            hwnd,
            conversation,
            widgets: Widgets::new(dir),
            alias_host: AliasHost::default(),
            alias_images: HashMap::new(),
            next_alias_image: 0x8100_0000,
            thumb_images: HashMap::new(),
            next_thumb_image: FIRST_THUMB_IMAGE,
            tick_at: None,
            placeholder_at: None,
            tip: (None, false),
            tip_at: None,
            map_host: crate::shell::widgets::map::MapHost::new(dir),
            map_images: HashMap::new(),
            hub_player_worker: crate::shell::player_picker::PlayerWorker::new(0x8400_0000),
            sudoku_next_tick: None,
            capturing: None,
            screen_job: None,
            screen_image: None,
            next_screen_image: 0x8300_0000,
            record_action: None,
            wanted_recording: None,
            dir: dir.to_owned(),
            view,
            session: Session::new(),
            attachments: Vec::new(),
            widths: Widths::new(),
            drawn: Drawn::default(),
            scroller: None,
            hub_layers: None,
            drawn_at: Instant::now(),
            editor_id: None,
            caret_edges: (true, true),
            pointer: None,
            scale: 1.0,
            language: language(),
            visible: false,
            blur: BlurHide::default(),
            dirty: true,
            started: Instant::now(),
            last_frame: Instant::now(),
        })
    }

    /// Shows the settings panel in place of the feed; an open one stays.
    pub fn open_settings(&mut self, page: impl FnOnce() -> SettingsPage) {
        self.close_popups();
        self.close_recordings();
        self.view.side = None;
        self.view.settings.get_or_insert_with(|| Box::new(page()));
        self.dirty = true;
    }

    /// The settings are open: goes to where Claude's limits are connected.
    pub fn show_claude_limits(&mut self) {
        if let Some(page) = &mut self.view.settings {
            page.show_claude_limits();
            self.dirty = true;
        }
    }

    /// Shows the recordings panel in place of the feed, on the recording picked in the history.
    pub fn open_recordings(&mut self, page: impl FnOnce() -> Option<RecordingsPage>) {
        let wanted = self.wanted_recording.take();
        self.close_popups();
        self.close_settings();
        self.view.side = None;
        if self.view.recordings_page.is_none() {
            self.view.recordings_page = page().map(Box::new);
        }
        if let (Some(page), Some(id)) = (&mut self.view.recordings_page, wanted) {
            page.select_id(&id);
        }
        self.dirty = true;
    }

    /// What was asked elsewhere is answered in the feed, whatever was left open over it.
    fn show_feed(&mut self) {
        self.close_panels();
        self.view.side = None;
    }

    /// Both panels give the feed back.
    fn close_panels(&mut self) {
        self.close_settings();
        self.close_recordings();
    }

    fn close_recordings(&mut self) {
        if let Some(mut page) = self.view.recordings_page.take() {
            page.close();
            self.collect_recordings(&mut page);
            self.dirty = true;
        }
    }

    fn collect_recordings(&mut self, page: &mut RecordingsPage) {
        self.effects.append(&mut page.effects);
        if std::mem::take(&mut page.changed) {
            self.effects.push(Effect::Changed);
        }
    }

    /// What the panels ask of the app.
    pub fn take_settings_effects(&mut self) -> Vec<Effect> {
        let mut effects = std::mem::take(&mut self.effects);
        if let Some(page) = &mut self.view.settings {
            effects.append(&mut page.effects);
        }
        if let Some(mut page) = self.view.recordings_page.take() {
            self.collect_recordings(&mut page);
            effects.append(&mut self.effects);
            self.view.recordings_page = Some(page);
        }
        effects
    }

    pub fn take_record(&mut self) -> Option<(RecordAction, String)> {
        self.record_action.take()
    }

    pub fn current_session(&self) -> &str {
        self.conversation.current()
    }

    pub fn sync_session(&mut self, id: &str) {
        match self.conversation.reload_session(id, false) {
            Ok(true) => {
                self.view.feed.scroll_to_end();
                self.dirty = true;
            }
            Ok(false) => self.dirty = true,
            Err(e) => warn!("chat: sync session: {e}"),
        }
    }

    pub fn open_session(&mut self, id: &str) {
        self.close_popups();
        self.view.side = None;
        self.close_panels();
        self.view.placeholder.reset();
        self.view.selection = None;
        if let Err(e) = self.conversation.reload_session(id, true) {
            warn!("chat: open session: {e}");
            self.view.notice = e.to_string();
        } else {
            self.view.feed.scroll_to_end();
        }
        self.dirty = true;
    }

    fn close_settings(&mut self) {
        if let Some(mut page) = self.view.settings.take() {
            page.close();
            self.effects.append(&mut page.effects);
            CAPTURING.with(|c| c.set(false));
            echo_platform::keys::suspend(false);
        }
        self.dirty = true;
    }

    fn refresh_language_widgets(&mut self, settings: &Settings, ui_lang: Language) {
        let lang = if ui_lang == Language::Uk { "uk" } else { "en" };
        if let Some(w) = widgets::hub_cached_for(&self.dir, settings, "weather", ui_lang) {
            self.widgets.live.insert("hub:weather".into(), w);
        } else if let Some(Widget::Weather { state: Load::Ready(w), .. }) = self.widgets.live.get_mut("hub:weather") {
            if let Some(code) = w.sky.code {
                w.condition = echo_brain::feeds::weather::condition(code, lang).to_string();
            }
        }
        if let Some(Widget::Weather { state: Load::Ready(w), .. }) = self.widgets.live.get_mut("side:weather") {
            if let Some(code) = w.sky.code {
                w.condition = echo_brain::feeds::weather::condition(code, lang).to_string();
            }
        }
        if self.widgets.live.contains_key("hub:rates") {
            if let Ok(rates) = widgets::hub_rates_for(&self.dir, settings, true, ui_lang) {
                self.widgets.live.insert(
                    "hub:rates".into(),
                    Widget::Currency {
                        crypto: false,
                        query: (1.0, rates.from.clone(), rates.to.clone()),
                        state: Load::Ready(rates),
                    },
                );
            }
        }
        if !matches!(settings.news_language.as_str(), "uk" | "en") {
            if let Some(w) = widgets::hub_cached_for(&self.dir, settings, "news", ui_lang) {
                self.widgets.live.insert("hub:news".into(), w);
            }
        }
        if self.widgets.live.contains_key("side:calculator") {
            self.widgets.live.insert("side:calculator".into(), SideTab::Calculator.open(widgets::now_ms()).0);
        }
        if matches!(self.widgets.live.get("side:files"), Some(Widget::Files { query, state: Load::Failed(_) }) if query.is_empty())
        {
            self.widgets.live.insert("side:files".into(), SideTab::Files.open(widgets::now_ms()).0);
        }
        self.view.hub.due = None;
        self.dirty = true;
    }

    pub fn refresh_language(&mut self) {
        let cur = language();
        if cur == self.language {
            return;
        }
        self.language = cur;
        let settings = self.conversation.settings.clone();
        self.refresh_language_widgets(&settings, cur);
    }

    pub fn set_settings(&mut self, settings: &Settings) {
        let old = &self.conversation.settings;
        let lang_changed = old.language != settings.language;
        let ui_lang = if settings.language == "uk" { Language::Uk } else { Language::En };
        let weather_target_changed =
            old.default_city != settings.default_city || old.weather_units != settings.weather_units;
        let rates_target_changed = old.hub_rates != settings.hub_rates
            || old.currency_provider != settings.currency_provider
            || old.currency_base != settings.currency_base
            || old.currency_quote != settings.currency_quote;
        let news_target_changed = old.news_language != settings.news_language;

        if weather_target_changed {
            self.widgets.live.remove("hub:weather");
            self.view.hub.due = None;
        }
        if rates_target_changed {
            self.widgets.live.remove("hub:rates");
            self.view.hub.due = None;
            self.view.hub.rates_rx = None;
        }
        if news_target_changed {
            if let Some(w) = widgets::hub_cached_for(&self.dir, settings, "news", ui_lang) {
                self.widgets.live.insert("hub:news".into(), w);
            } else {
                self.widgets.live.remove("hub:news");
            }
            self.view.hub.due = None;
        }
        if lang_changed {
            self.refresh_language_widgets(settings, ui_lang);
            self.language = ui_lang;
        }
        // Another window (the wizard) may have changed what the panel shows.
        if let Some(page) = self.view.settings.as_mut().filter(|p| p.settings != *settings) {
            page.reload();
        }
        if let Some(page) = &mut self.view.recordings_page {
            page.set_settings(settings);
        }
        self.view.panel.configure(settings);
        self.view.hub.configure(settings);
        self.conversation.set_settings(settings);
        self.dirty = true;
    }

    /// The chat is what the user is working in.
    pub fn in_front(&self) -> bool {
        // SAFETY: no arguments.
        self.visible && unsafe { GetForegroundWindow() } == self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Hidden and nothing left to wait for: the owner may drop it.
    pub fn is_done(&self) -> bool {
        !self.visible && !self.conversation.is_busy() && !self.has_leftovers()
    }

    pub fn draft(&self) -> String {
        self.view.editor.editor.text()
    }

    /// Opens next to `anchor` (screen px of the pill) or centred, or brings the window forward.
    pub fn show(
        &mut self,
        gfx: &Gfx,
        theme: &Theme,
        monitor: Monitor,
        anchor: Option<(i32, i32)>,
        data: &crate::shell::view::BarData,
    ) {
        let test = std::env::var_os("ECHO_TEST").is_some();
        // A wait to hide from before ends here; Windows may refuse the focus below.
        self.blur = BlurHide::default();
        if !self.visible {
            self.scale = echo_gfx::metrics::dpi_scale(monitor.dpi);
            let work =
                screen_side::Rect::new(monitor.work.left, monitor.work.top, monitor.work.right, monitor.work.bottom);
            let px = |v: f32| (v * self.scale) as i32;
            let saved = settings_store::load(&self.dir).0;
            let saved = saved.remember_window_size.then_some((saved.window_width, saved.window_height));
            let (w, h) = open_size(saved, MIN_SIZE, (view::WIDTH, view::HEIGHT));
            let rect = placement(work, anchor, px(w), px(h), px(8.0));
            DRAG_ZONE.with(|z| z.set((RECT::default(), self.scale)));
            self.visible = true;
            self.prime_hub();
            self.hub_snapshot(data);
            self.dirty = true;
            self.sync_placeholder_timer(true);
            // SAFETY: positions our own window without showing or activating it.
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            self.render(gfx, theme, Input::default());
            if animations_enabled() {
                if let Err(e) = self.grow(gfx, grow_origin(rect, anchor)) {
                    warn!("chat: grow motion: {e}");
                }
            }
        }
        // A model may have been downloaded since the settings were last read.
        self.conversation.refresh_answering();
        // SAFETY: shows our own window; ECHO_TEST keeps the user's focus where it is.
        unsafe {
            let command = if test {
                SW_SHOWNOACTIVATE
            } else if IsIconic(self.hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(self.hwnd, command);
            // From a hotkey this process may not have the last input: a plain call is refused.
            if !test {
                echo_platform::focus::take(self.hwnd);
            }
        }
    }

    /// Keeps the size the user gave the window, in logical px.
    fn save_size(&mut self) {
        // SAFETY: asks about our own window.
        if unsafe { IsZoomed(self.hwnd).as_bool() || IsIconic(self.hwnd).as_bool() } {
            return;
        }
        let (w, h) = self.size();
        let (w, h) = (w.round() as i32, h.round() as i32);
        let saved = settings_store::load(&self.dir).0;
        if !saved.remember_window_size || (saved.window_width, saved.window_height) == (w, h) {
            return;
        }
        let update = |s: &mut Settings| (s.window_width, s.window_height) = (w, h);
        if let Err(e) = settings_store::update(&self.dir, update) {
            warn!("chat: window size: {e}");
        }
    }

    /// Scales and fades the content out of the point it was opened from. Runs in DWM.
    fn grow(&self, gfx: &Gfx, origin: (f32, f32)) -> Result<()> {
        let compositor = gfx.compositor();
        let root: Visual = self.target.root().cast()?;
        root.SetCenterPoint(Vector3 { X: origin.0, Y: origin.1, Z: 0.0 })?;
        let duration = TimeSpan { Duration: 2_200_000 };
        let ease =
            compositor.CreateCubicBezierEasingFunction(Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 })?;
        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        scale.InsertKeyFrame(0.0, Vector3 { X: 0.3, Y: 0.3, Z: 1.0 })?;
        scale.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: 1.0, Y: 1.0, Z: 1.0 }, &ease)?;
        scale.SetDuration(duration)?;
        root.StartAnimation(&HSTRING::from("Scale"), &scale)?;
        let fade = compositor.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.0, 0.0)?;
        fade.InsertKeyFrame(1.0, 1.0)?;
        fade.SetDuration(duration)?;
        root.StartAnimation(&HSTRING::from("Opacity"), &fade)
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        crate::shell::widgets::sudoku::save(&self.dir, &self.view.sudoku);
        self.sudoku_next_tick = None;
        self.view.hub.cancel_drag();
        self.view.dragging_files = false;
        self.map_host.release(&mut self.map_images);
        self.view.tile_ids.clear();
        self.close_panels();
        self.view.side = None;
        self.visible = false;
        if let Some(layers) = self.hub_layers.take() {
            if let Err(e) = layers.remove(&self.visual) {
                warn!("chat: {e}");
            }
        }
        self.placeholder_at = None;
        self.session.tooltip.dismiss();
        self.tip = (None, false);
        self.tip_at = None;
        // SAFETY: hides our own window.
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        self.surface = None;
        self.drawn.clear();
        if let Err(e) = self.drop_scroller() {
            warn!("chat: {e}");
        }
        self.widths = Widths::new();
        self.close_popups();
        self.search = None;
        self.queried.clear();
        self.view.suggestions = Suggestions::default();
        self.view.row_icons.clear();
    }

    /// True when something was open.
    fn close_popups(&mut self) -> bool {
        let player = self.view.hub.player_picker.open;
        if player {
            self.close_hub_player_chooser();
        }
        let rate_select = self.view.hub.rate_select.iter_mut().fold(false, |any, s| {
            let was = s.open;
            s.close();
            any | was
        });
        let rates_choosing = std::mem::take(&mut self.view.hub.rates_choosing);
        let open = std::mem::take(&mut self.view.models_open)
            | std::mem::take(&mut self.view.history_open)
            | self.view.quick.take().is_some();
        let editing = self.view.rename.take().is_some();
        self.view.confirm_delete.take().is_some() | editing | open | player | rate_select | rates_choosing
    }

    /// The timer the loop needs: only while the feed is easing towards a wheel target.
    pub(super) fn minimized(&self) -> bool {
        // SAFETY: reading our own window's minimized state.
        unsafe { IsIconic(self.hwnd).as_bool() }
    }

    pub fn next_wake(&self) -> Option<Duration> {
        if !self.visible {
            return None;
        }
        if self.view.hub.edge_tick && self.hub_visible() {
            return Some(FRAME);
        }
        if self.view.feed.is_moving()
            || self.view.news_scrolling()
            || (self.view.side.is_some() && self.view.panel.scroll.is_moving())
            || self.view.quick.as_ref().is_some_and(AliasesPanel::is_scrolling)
            || self.view.hub.rate_select.iter().any(echo_ui::SelectState::is_scrolling)
        {
            return Some(FRAME);
        }
        if self.view.recordings_page.as_ref().is_some_and(|p| p.is_scrolling()) {
            return Some(FRAME);
        }
        let mut wake = self.tick_at.map(|at| at.saturating_duration_since(Instant::now()));
        if self.hub_visible() {
            if let Some(at) = self.view.hub.due {
                let d = at.saturating_duration_since(Instant::now());
                wake = Some(wake.map_or(d, |w| w.min(d)));
            }
        }
        if let Some(d) = self.blur.wait(self.started.elapsed()) {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if self.spinner_turns() {
            let d = SPIN_FRAME.saturating_sub(self.drawn_at.elapsed());
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.view.settings.as_ref().and_then(|p| p.limit_wake()) {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.view.settings.as_ref().and_then(|p| p.runtime_wake()) {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if self.hub_has("system") {
            if let Some(at) = self.view.hub.system_due {
                let d = at.saturating_duration_since(Instant::now());
                wake = Some(wake.map_or(d, |w| w.min(d)));
            }
        }
        // The player position, only while something plays.
        if let Some(d) = self.view.recordings_page.as_ref().and_then(|p| p.wake()) {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(at) = self.tip_at {
            let d = at.saturating_duration_since(Instant::now());
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.alias_host.next_wake() {
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(at) = self.placeholder_at {
            let d = at.saturating_duration_since(Instant::now());
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        if let Some(at) = self.view.panel.screen.copied_until {
            let d = at.saturating_duration_since(Instant::now());
            wake = Some(wake.map_or(d, |w| w.min(d)));
        }
        wake
    }

    pub fn take_timer_requests(&mut self) -> Vec<TimerRequest> {
        std::mem::take(&mut self.widgets.runner.timers)
    }

    /// Ids of the widgets on screen: the open chat's and the companion tab's.
    fn shown_widgets(&self) -> impl Iterator<Item = &Widget> {
        let current = self.conversation.current();
        let side = self.view.side.and_then(PanelTab::widget).map(SideTab::id);
        // The timer tab shows the stopwatch too.
        let watch = side.filter(|s| *s == SideTab::Timer.id()).map(|_| SideTab::Stopwatch.id());
        self.widgets
            .live
            .iter()
            .filter(move |(id, _)| {
                Some(id.as_str()) == side
                    || Some(id.as_str()) == watch
                    || self.widgets.sessions.get(*id).is_some_and(|s| s == current)
            })
            .map(|(_, w)| w)
    }

    fn widget_updates(&mut self) {
        if self.widgets.poll_updates(&mut self.conversation) {
            self.dirty = true;
        }
    }

    fn press_widget(&mut self, id: String, cmd: &Cmd) {
        if let Cmd::OpenTab(tab_id) = cmd {
            if let Some(Widget::Map { state: echo_core::widgets::Load::Ready(Some(loc)), .. }) =
                self.widgets.live.get(&id)
            {
                self.view.map.core.apply_location(loc.clone());
                self.view.map.core.query = loc.display_name.clone();
                self.view.map.search = echo_core::textbox::TextBox::from_text(&loc.display_name);
            }
            self.open_widget(tab_id);
            return;
        }
        self.widgets.press(&id, cmd, &mut self.conversation, &mut self.view.news_states);
    }

    /// Carries out what an answer asked for: tool calls and slash commands.
    fn run_todo(&mut self) {
        for todo in self.conversation.take_todo() {
            match todo {
                Todo::Widget { session, id, widget, effect } => {
                    self.widgets.sessions.insert(id.clone(), session);
                    self.widgets.live.insert(id.clone(), widget);
                    // Without an effect the widget waits for a click (a command to confirm).
                    if let Some(effect) = effect {
                        self.widgets.runner.perform(&id, effect);
                    }
                }
                Todo::Launch(echo_core::slash::Action::OpenSettings) => {
                    uiloop::post(echo_platform::uiloop::Event::OpenDialog(echo_platform::uiloop::Dialog::Settings));
                }
                Todo::Launch(action) => {
                    let catalog = super::brain::system_catalog();
                    let mut aliases = AliasStore::in_data_dir(&self.dir);
                    aliases.load();
                    let exec =
                        slash_exec::execute_action(action, "", SlashSurface::Chat, &self.dir, catalog, &aliases, false);
                    self.apply_action_exec("", exec, false);
                }
            }
            self.dirty = true;
        }
    }

    /// The calculator drawer: the card follows what is typed.
    fn calculate(&mut self, expression: &str) {
        let expression = expression.trim().to_owned();
        let result = echo_core::resolve::evaluate_calc(&expression).map(|r| r.1);
        self.widgets.live.insert(SideTab::Calculator.id().into(), Widget::Calculator { expression, result });
        self.dirty = true;
    }

    fn find_files(&mut self, query: String) {
        let action = echo_core::slash::Action::FindFiles { query };
        if let Some((widget, effect)) = Widget::from_action(&action, widgets::now_ms()) {
            self.widgets.live.insert(SideTab::Files.id().into(), widget);
            if let Some(effect) = effect {
                self.widgets.runner.perform(SideTab::Files.id(), effect);
            }
        }
        self.dirty = true;
    }

    /// Ctrl+C on text picked in an answer; a selection in the composer wins.
    fn copy_selection(&mut self) -> bool {
        let paneled = self.view.settings.is_some() || self.view.recordings_page.is_some();
        let visible = !paneled && self.view.side.is_none() && !self.view.history_open;
        let Some(selection) = self.view.selection.as_ref().filter(|s| visible && !s.text.is_empty()) else {
            return false;
        };
        if self.view.editor.editor.has_selection() {
            return false;
        }
        copy(&selection.text);
        true
    }

    /// `/export`: the file goes to `Documents\Echo`; the notice says where.
    fn export(&mut self, request: Request) {
        let title = self.conversation.headers.iter().find(|h| h.id == self.conversation.current());
        let title = title.map_or_else(String::new, |h| h.title.clone());
        let result = documents::export_dir()
            .ok_or_else(|| tr("The Documents folder was not found.").to_owned())
            .and_then(|dir| {
                let now = widgets::now_ms() / 1000;
                documents::export(&dir, &title, self.conversation.messages(), request, now)
            });
        self.view.notice = match result {
            Ok(path) => format!("{} {}", tr("Saved:"), path.display()),
            Err(e) => e,
        };
        self.dirty = true;
    }

    /// Captures on a worker (OCR takes a moment); the window leaves itself out of the picture.
    fn start_capture(&mut self, mode: ScreenMode, words: String) {
        if self.capturing.is_some() {
            return;
        }
        let monitor = self.own_monitor();
        let dir = self.dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = self.spawn_unseen(true, tx, move || {
            let source = capture::System { monitor, below: None };
            capture::take(&source, mode, &dir, widgets::now_ms())
        });
        match spawned {
            Ok(()) => {
                self.capturing = Some((rx, words));
                self.view.notice = tr("Capturing the screen…").into();
            }
            Err(e) => self.view.notice = e.to_string(),
        }
        self.dirty = true;
    }

    fn capture_done(&mut self) {
        let Some((rx, _)) = &self.capturing else { return };
        let Ok(result) = rx.try_recv() else { return };
        let Some((_, words)) = self.capturing.take() else { return };
        self.view.notice.clear();
        match result {
            Ok(file) => {
                self.attachments.push(file);
                self.sync_thumbnails();
                // Words typed after the command are the question: send at once.
                if !words.is_empty() {
                    self.view.editor = echo_ui::EditorState::from_text(&words);
                    self.send_draft();
                }
            }
            Err(e) => self.view.notice = e,
        }
        self.dirty = true;
    }

    fn apply_action_exec(&mut self, line: &str, exec: ActionExec, allow_ask: bool) {
        match exec {
            ActionExec::Widget { widget, effect, settings_changed } => {
                if settings_changed {
                    self.effects.push(Effect::Changed);
                    let settings = settings_store::load(&self.dir).0;
                    self.set_settings(&settings);
                }
                match self.conversation.add_widget(line, &widget) {
                    Ok(id) => {
                        self.widgets.sessions.insert(id.clone(), self.conversation.current().to_owned());
                        self.widgets.live.insert(id.clone(), *widget);
                        if let Some(effect) = effect {
                            self.widgets.runner.perform(&id, effect);
                        }
                        if allow_ask {
                            self.view.editor = echo_ui::EditorState::new();
                        }
                        self.view.notice.clear();
                        self.view.side = None;
                        self.view.feed.scroll_to_end();
                    }
                    Err(e) => {
                        warn!("chat: widget: {e}");
                        self.view.notice = e.to_string();
                    }
                }
            }
            ActionExec::Performed => {
                if allow_ask {
                    self.view.editor = echo_ui::EditorState::new();
                }
                self.view.notice.clear();
            }
            ActionExec::OpenSettings => {
                if allow_ask {
                    self.view.editor = echo_ui::EditorState::new();
                }
                self.view.notice.clear();
                uiloop::post(echo_platform::uiloop::Event::OpenDialog(echo_platform::uiloop::Dialog::Settings));
            }
            ActionExec::Record { action, arg } => {
                if allow_ask {
                    self.view.editor = echo_ui::EditorState::new();
                }
                self.view.notice.clear();
                self.record_action = Some((action, arg));
                uiloop::post(Event::WorkerReady);
            }
            ActionExec::ScreenCapture { mode, words } => {
                if allow_ask {
                    self.view.editor = echo_ui::EditorState::new();
                }
                self.start_capture(mode, words);
            }
            ActionExec::AskAi(prompt) if allow_ask => {
                self.view.editor = echo_ui::EditorState::new();
                self.view.notice.clear();
                let attachments = std::mem::take(&mut self.attachments);
                self.sync_thumbnails();
                if let Err(e) = self.conversation.send(&prompt, attachments) {
                    warn!("chat: ask: {e}");
                    self.view.notice = e.to_string();
                } else {
                    self.view.feed.scroll_to_end();
                }
            }
            ActionExec::AskAi(_) | ActionExec::HandOffChat(_) => {}
            ActionExec::Failed(message) => {
                self.view.notice = message;
            }
        }
        self.dirty = true;
    }

    /// `/calc` and friends are answered here; true when the line was taken.
    fn submit_command(&mut self, line: &str) -> bool {
        let trimmed = line.trim();
        if !trimmed.starts_with('/') {
            return false;
        }
        // What the command answers with goes to the feed, which the recordings cover.
        self.close_recordings();
        if let Some(request) = echo_core::chat::export::parse_command(trimmed) {
            self.export(request);
            self.view.editor = echo_ui::EditorState::new();
            return true;
        }
        if let Some((mode, words)) = capture::command(trimmed) {
            self.view.editor = echo_ui::EditorState::new();
            self.start_capture(mode, words);
            return true;
        }
        let mut aliases = AliasStore::in_data_dir(&self.dir);
        aliases.load();
        // The app scan is only for lines that can name an app or a project.
        let mut catalog: &[_] = &[];
        let mut parsed = slash_exec::run_line(trimmed, &self.dir, catalog, &aliases);
        if parsed.as_ref().map_or(true, slash_exec::needs_catalog) {
            catalog = super::brain::system_catalog();
            parsed = slash_exec::run_line(trimmed, &self.dir, catalog, &aliases);
        }
        match parsed {
            Ok(action) => {
                let exec = slash_exec::execute_action(
                    action,
                    trimmed,
                    SlashSurface::Chat,
                    &self.dir,
                    catalog,
                    &aliases,
                    false,
                );
                self.apply_action_exec(trimmed, exec, true);
            }
            Err(message) => {
                self.view.notice = message;
                self.dirty = true;
            }
        }
        true
    }

    /// Asks `prompt` in a new chat.
    pub fn ask(&mut self, prompt: &str) {
        self.show_feed();
        let sent = self.conversation.new_chat().and_then(|()| {
            if self.submit_command(prompt) {
                Ok(())
            } else {
                self.conversation.send(prompt, Vec::new())
            }
        });
        if let Err(e) = sent {
            warn!("chat: ask: {e}");
            self.view.notice = e.to_string();
        }
        self.dirty = true;
    }

    pub fn run_slash(&mut self, line: &str) {
        self.show_feed();
        if !self.submit_command(line) {
            self.ask(line);
        }
    }

    /// Shows a question answered elsewhere as a new chat.
    pub fn open_exchange(&mut self, prompt: &str, answer: &str) {
        self.show_feed();
        if let Err(e) = self.conversation.import_exchange(prompt, answer) {
            warn!("chat: handoff: {e}");
        }
        self.dirty = true;
    }

    pub fn update(&mut self, gfx: &Gfx, theme: &Theme) {
        self.look = Look::new(super::top::ROW_ICON, self.scale, theme);
        let mut events = EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
        merge_pointer(&mut events);
        // More of the same is already queued: its wake draws them all at once.
        if !events.is_empty()
            && events.iter().all(|e| matches!(e, WindowEvent::Input(i) if pointer_only(i)))
            && self.drawn_at.elapsed() < FRAME
            && self.pointer_queued()
        {
            EVENTS.with(|q| *q.borrow_mut() = events);
            return;
        }
        self.dirty |= self.conversation.poll();
        if let Some(page) = &mut self.view.settings {
            self.dirty |= page.poll();
        }
        // The page "About" and the dot on the settings button follow the update thread.
        let update = crate::shell::updater::status();
        if update != self.update {
            self.update = update;
            self.dirty = true;
        }
        self.run_todo();
        self.widget_updates();
        self.sync_hub();
        if self.map_host.poll(&mut self.view.map.core, &mut self.map_images) {
            let map = &self.view.map.core;
            if !map.query.is_empty() && !map.loading && map.error.is_none() {
                if let Some((lat, lon)) = map.pin {
                    let location =
                        echo_core::widgets::map::MapLocation { lat, lon, display_name: map.location_name.clone() };
                    if self.conversation.settings.map_location.as_ref() != Some(&location) {
                        if let Err(e) = self.save_map_location(location) {
                            self.view.notice = e.to_string();
                        }
                    }
                }
            }
            self.view.tile_ids = self.map_host.tile_ids().clone();
            self.dirty = true;
        }
        if matches!(self.view.side, Some(PanelTab::Sudoku))
            && !self.view.sudoku.paused
            && !self.view.sudoku.won
            && self.sudoku_next_tick.is_some_and(|at| Instant::now() >= at)
        {
            self.view.sudoku.tick();
            // Moves, hiding and closing save too: the timer alone does not need every second.
            if self.view.sudoku.seconds % 10 == 0 {
                crate::shell::widgets::sudoku::save(&self.dir, &self.view.sudoku);
            }
            self.sudoku_next_tick = Some(Instant::now() + Duration::from_secs(1));
            self.dirty = true;
        }
        self.capture_done();
        self.screen_poll();
        self.files_picked();
        self.models_listed();
        self.dirty |= self.drawn_at.elapsed() >= SPIN_FRAME && self.spinner_turns();
        self.search_replies();
        self.dirty |= self.view.hub.edge_tick && self.hub_visible() && self.drawn_at.elapsed() >= FRAME;
        self.dirty |= self.view.news_scrolling();
        self.dirty |= self.view.side.is_some() && self.view.panel.scroll.is_moving();
        self.dirty |= self.view.hub.rate_select.iter().any(echo_ui::SelectState::is_scrolling);
        if let Some(panel) = &mut self.view.quick {
            if self.alias_host.poll(panel) {
                self.dirty = true;
            }
            if panel.is_scrolling() {
                self.dirty = true;
            }
        }
        self.dirty |= self.tick_at.is_some_and(|at| Instant::now() >= at);
        if self.tip_at.is_some_and(|at| Instant::now() >= at) {
            self.tip_at = None;
            self.dirty = true;
        }
        if let Some(page) = &mut self.view.recordings_page {
            self.dirty |= page.poll();
        }
        if self.placeholder_eligible() {
            if let Some(at) = self.placeholder_at {
                if Instant::now() >= at {
                    self.view.placeholder.advance();
                    self.placeholder_at = Some(Instant::now() + PLACEHOLDER_INTERVAL);
                    self.dirty = true;
                }
            } else {
                self.placeholder_at = Some(Instant::now() + PLACEHOLDER_INTERVAL);
            }
        } else {
            self.placeholder_at = None;
        }
        for event in events {
            if !self.visible {
                break;
            }
            match event {
                WindowEvent::Close => self.hide(),
                WindowEvent::Activated => self.refresh_clipboard(),
                WindowEvent::Resize => self.dirty = true,
                WindowEvent::Resized => self.save_size(),
                WindowEvent::Dpi(dpi, r) => {
                    self.scale = echo_gfx::metrics::dpi_scale(dpi);
                    self.widths.clear();
                    self.dirty = true;
                    // SAFETY: moves our own window to the rect Windows suggested.
                    let _ = unsafe {
                        SetWindowPos(
                            self.hwnd,
                            None,
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        )
                    };
                }
                WindowEvent::Drop(DropEvent::Enter) => {
                    self.view.dragging_files = true;
                    self.dirty = true;
                }
                WindowEvent::Drop(DropEvent::Leave) => {
                    self.view.dragging_files = false;
                    self.dirty = true;
                }
                WindowEvent::Drop(DropEvent::Files(files)) => {
                    self.view.dragging_files = false;
                    self.attach(files);
                    // The program they came from is in front, and the chat would hide from it.
                    echo_platform::focus::take(self.hwnd);
                }
                WindowEvent::Capture(vk, mods) => {
                    if let Some(page) = &mut self.view.settings {
                        page.key(vk, mods);
                        self.dirty = true;
                    }
                }
                WindowEvent::Paste => self.paste(gfx, theme),
                WindowEvent::ContextMenu => {
                    if let Some(panel) = &mut self.view.quick {
                        panel.trigger_context_menu();
                        self.dirty = true;
                    }
                }
                // The aliases rows take a right click like any other view input.
                WindowEvent::Menu(p) if self.view.quick.is_some() => {
                    self.input(gfx, theme, Input::at(p).press(Button::Right));
                    self.input(gfx, theme, Input::at(p).release(Button::Right));
                }
                WindowEvent::Menu(p) => {
                    let at = Point::new(p.x / self.scale, p.y / self.scale);
                    let paneled = self.view.settings.is_some() || self.view.recordings_page.is_some();
                    if !paneled && self.view.side.is_none() && self.view.chip.contains(at) {
                        self.act(Msg::ToggleProviders);
                    }
                }
                WindowEvent::Input(input) => self.input(gfx, theme, input),
            }
        }
        if !self.visible {
            return;
        }
        if self.view.feed.is_moving() {
            let now = Instant::now();
            let dt = now.duration_since(self.last_frame).min(Duration::from_millis(50));
            if dt >= FRAME || self.dirty {
                self.view.feed.advance(dt.as_secs_f32());
                self.last_frame = now;
                self.dirty = true;
            }
        }
        if self.surface.as_ref().is_some_and(|s| s.is_stale(gfx)) {
            self.drawn.clear();
            self.dirty = true;
        }
        if self.dirty {
            self.render(gfx, theme, Input::default());
        }
        self.sync_placeholder_timer(false);
    }

    fn placeholder_eligible(&self) -> bool {
        // SAFETY: reading our own window's minimized state.
        let iconic = unsafe { IsIconic(self.hwnd).as_bool() };
        let occluded = self.view.settings.is_some()
            || self.view.recordings_page.is_some()
            || self.view.side.is_some()
            || self.view.history_open
            || self.view.models_open
            || self.view.quick.is_some()
            || self.conversation.is_streaming();
        PlaceholderRotator::can_tick(
            self.visible && !iconic,
            self.view.editor.editor.is_empty(),
            !self.attachments.is_empty(),
            occluded,
        )
    }

    fn sync_placeholder_timer(&mut self, reset: bool) {
        if !self.placeholder_eligible() {
            self.placeholder_at = None;
            return;
        }
        if reset || self.placeholder_at.is_none() {
            self.placeholder_at = Some(Instant::now() + PLACEHOLDER_INTERVAL);
        }
    }

    fn sync_thumbnails(&mut self) {
        self.view.thumbnails.retain(|path, id| {
            let keep = self.attachments.iter().any(|a| a.path == *path);
            if !keep {
                self.thumb_images.remove(id);
            }
            keep
        });
        for file in &self.attachments {
            if !is_image_attachment(&file.name, &file.mime_type) || self.view.thumbnails.contains_key(&file.path) {
                continue;
            }
            if let Some(img) = load_thumbnail(Path::new(&file.path)) {
                let id = ImageId(self.next_thumb_image);
                self.next_thumb_image = self.next_thumb_image.wrapping_add(1).max(FIRST_THUMB_IMAGE);
                self.thumb_images.insert(id, img);
                self.view.thumbnails.insert(file.path.clone(), id);
            }
        }
    }

    fn paste(&mut self, gfx: &Gfx, theme: &Theme) {
        let files = echo_platform::screen::get_clipboard_files().unwrap_or_default();
        if !files.is_empty() {
            self.attach(files.into_iter().map(PathBuf::from).collect());
            return;
        }
        let text = echo_platform::screen::get_clipboard_text().ok().flatten();
        if text.is_none() {
            if let Some(image) = echo_platform::screen::get_clipboard_captured_image().ok().flatten() {
                match capture::save_image(&image, &self.dir, widgets::now_ms()) {
                    Ok(file) => self.attach(vec![PathBuf::from(file.path)]),
                    Err(e) => {
                        self.view.notice = e;
                        self.dirty = true;
                    }
                }
                return;
            }
        }
        let mut input = Input::default().with_key(KeyPress { key: Key::Char('V'), mods: mods() });
        input.paste = text;
        self.input(gfx, theme, input);
    }

    pub fn attach(&mut self, files: Vec<PathBuf>) {
        self.view.notice.clear();
        for path in files {
            let text = path.to_string_lossy().into_owned();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| text.clone());
            let Some(meta) = std::fs::metadata(&path).ok().filter(|m| m.is_file()) else {
                self.view.notice = format!("{name}: {}", tr("Only files can be attached."));
                continue;
            };
            let current: Vec<&str> = self.attachments.iter().map(|a| a.path.as_str()).collect();
            match accept_attachment(&current, &text, meta.len()) {
                Ok(()) => self.attachments.push(FileAttachment {
                    mime_type: mime_for(&name).into(),
                    size: meta.len() as i64,
                    path: text,
                    name,
                }),
                Err(Reject::Duplicate) => {}
                Err(Reject::TooMany) => self.view.notice = tr("Too many attachments.").into(),
                Err(Reject::TooLarge) => self.view.notice = format!("{name}: {}", tr("The file is too large.")),
            }
        }
        self.sync_thumbnails();
        self.dirty = true;
    }

    fn size(&self) -> (f32, f32) {
        let mut rect = RECT::default();
        // SAFETY: valid out pointer for our own window.
        let _ = unsafe { GetClientRect(self.hwnd, &mut rect) };
        (rect.right.max(1) as f32 / self.scale, rect.bottom.max(1) as f32 / self.scale)
    }

    fn pointer_queued(&self) -> bool {
        [WM_MOUSEMOVE, WM_MOUSEWHEEL].into_iter().any(|m| {
            let mut msg = MSG::default();
            // SAFETY: looks at our own window's queue without removing anything.
            unsafe { PeekMessageW(&mut msg, Some(self.hwnd), m, m, PM_NOREMOVE) }.as_bool()
        })
    }

    /// The pointer moved within the control it is on: the settings panel looks the same.
    fn moved_in_place(&self, input: &Input) -> bool {
        let still = (self.view.settings.is_some() || self.view.recordings_page.is_some())
            && self.view.side.is_none()
            && self.view.quick.is_none()
            && !self.dirty
            && pointer_only(input)
            && input.wheel == Point::default();
        let (Some(p), Some(_)) = (input.pointer.filter(|_| still), self.pointer) else { return false };
        let hit = self.session.frame().hit_test(p);
        // A tooltip waits for later moves over its control.
        hit.map(|h| h.id) == self.session.interaction.hovered() && hit.is_none_or(|h| h.tooltip.is_none())
    }

    fn input(&mut self, gfx: &Gfx, theme: &Theme, mut input: Input) {
        input.time_ms = self.started.elapsed().as_millis() as u64;
        if let Some(p) = &mut input.pointer {
            p.x /= self.scale;
            p.y /= self.scale;
        }
        let composing = self.view.editor.editor.is_composing();
        if let Some(k) = input.keys.first().copied().filter(|_| !composing) {
            if self.view.suggesting() && self.suggestion_key(k) {
                self.dirty = true;
                self.render(gfx, theme, Input::default());
                return;
            }
            if self.history_key(k) {
                self.render(gfx, theme, Input::default());
                return;
            }
            if self.hub_visible() && matches!(k.key, Key::PageUp | Key::PageDown) {
                let delta = self.view.hub.viewport.h * if k.key == Key::PageDown { 0.8 } else { -0.8 };
                self.view.hub.offset = (self.view.hub.offset + delta).clamp(0.0, self.view.hub.max_scroll);
                self.dirty = true;
                self.render(gfx, theme, Input::default());
                return;
            }
            if k.key == Key::Escape {
                if self.view.hub.drag.is_some() {
                    self.render(gfx, theme, input);
                    return;
                }
                if let Some(panel) = &mut self.view.quick {
                    if panel.escape() {
                        self.dirty = true;
                        return;
                    }
                }
                if self.view.hub.player_picker.open && self.view.hub.player_picker.escape() {
                    self.dirty = true;
                    return;
                }
                if self.view.hub.rate_select.iter().any(|s| s.open) {
                    for s in &mut self.view.hub.rate_select {
                        s.close();
                    }
                    self.dirty = true;
                    return;
                }
                if self.close_popups() {
                    self.dirty = true;
                } else if let Some(page) = &mut self.view.settings {
                    if !page.escape() {
                        self.close_settings();
                    }
                    self.dirty = true;
                } else if let Some(page) = &mut self.view.recordings_page {
                    if !page.escape() {
                        self.close_recordings();
                    }
                    self.dirty = true;
                } else if self.view.side.take().is_some() {
                    self.dirty = true;
                } else if self.conversation.is_streaming() {
                    self.act(Msg::Stop);
                } else {
                    self.hide();
                }
                return;
            }
            if k.key == Key::Char('C') && k.mods.ctrl && self.copy_selection() {
                return;
            }
            if k.key == Key::Char('N') && k.mods.ctrl {
                self.act(Msg::NewChat);
                return;
            }
            if k.mods.alt && matches!(k.key, Key::Left | Key::Right) {
                self.act(Msg::ToggleSide(k.key == Key::Left));
                return;
            }
        }
        if input.wheel.y != 0.0 {
            if let Some(p) = input.pointer {
                if self.view.wheel(p, input.wheel.y, self.size()) {
                    input.wheel = Point::default();
                    self.last_frame = Instant::now() - FRAME;
                    self.dirty = true;
                }
            }
        }
        let still = self.moved_in_place(&input);
        self.pointer = input.pointer;
        if !still {
            self.render(gfx, theme, input);
        }
    }

    fn act(&mut self, action: Msg) {
        let armed = self.view.confirm_delete.take();
        let result = match action {
            Msg::NewChat => {
                self.close_popups();
                self.view.side = None;
                self.view.history_open = false;
                self.close_panels();
                self.view.placeholder.reset();
                self.view.selection = None;
                self.conversation.new_chat()
            }
            Msg::Select(id) => {
                self.view.history_open = false;
                self.view.side = None;
                self.close_panels();
                self.view.placeholder.reset();
                self.view.selection = None;
                self.conversation.select(&id)
            }
            Msg::Favorite(id, on) => self.conversation.set_favorite(&id, on),
            Msg::Delete(id) if armed.as_deref() == Some(&id) => self.conversation.delete(&id),
            Msg::Delete(id) => {
                self.view.confirm_delete = Some(id);
                Ok(())
            }
            Msg::Stop => {
                self.conversation.cancel();
                Ok(())
            }
            Msg::Continue => {
                self.conversation.resume();
                self.view.feed.scroll_to_end();
                Ok(())
            }
            Msg::ToggleModels => {
                let open = !self.view.models_open;
                self.close_popups();
                if open {
                    self.open_models(false);
                }
                Ok(())
            }
            Msg::ToggleProviders => {
                self.close_popups();
                self.view.models.providers = true;
                self.view.models_open = true;
                Ok(())
            }
            Msg::RefreshModels => {
                self.open_models(true);
                Ok(())
            }
            Msg::PickModel(model) => {
                self.view.models_open = false;
                self.pick_model(model)
            }
            Msg::AiSettings => {
                self.close_popups();
                uiloop::post(Event::OpenDialog(uiloop::Dialog::Settings));
                Ok(())
            }
            Msg::ToggleHistory => {
                let open = !self.view.history_open;
                self.close_popups();
                self.view.history_open = open;
                self.view.history_scroll = 0.0;
                self.view.history_search = Default::default();
                self.view.history_found = None;
                Ok(())
            }
            Msg::Export => {
                self.view.history_open = false;
                self.export(Request { format: echo_core::chat::export::Format::Docx, all: true });
                Ok(())
            }
            // Unsaved edits and a running save or delete keep the popover open.
            Msg::ToggleQuick if self.view.quick.as_ref().is_some_and(AliasesPanel::hold_open) => Ok(()),
            Msg::ToggleQuick => {
                let open = self.view.quick.is_none();
                self.close_popups();
                if open {
                    let mut panel = AliasesPanel::new(FormMode::Alias);
                    let list = alias_worker::load_all_workflows(&self.dir);
                    AliasHost::sync_custom_icons(
                        &list,
                        &mut panel,
                        &mut self.alias_images,
                        &mut self.next_alias_image,
                        0x8100_0000,
                    );
                    panel.set_workflows(list);
                    panel.open_list();
                    self.view.quick = Some(panel);
                }
                Ok(())
            }
            Msg::PickProvider(id) => {
                self.view.models_open = false;
                let picked = self.pick_provider(id);
                if picked.is_ok() && id == "claude_code" {
                    self.view.notice = crate::shell::subscriptions::claude_note().into();
                }
                picked
            }
            Msg::Capture => {
                self.start_capture(ScreenMode::Screen, String::new());
                Ok(())
            }
            Msg::Attach => {
                self.pick_files();
                Ok(())
            }
            Msg::Voice => {
                uiloop::post(Event::VoiceToggle);
                Ok(())
            }
            Msg::Settings => {
                if self.view.settings.is_some() {
                    self.close_settings();
                } else {
                    self.close_popups();
                    uiloop::post(Event::OpenDialog(uiloop::Dialog::Settings));
                }
                Ok(())
            }
            Msg::Inside => Ok(()),
            Msg::HistoryTab(recordings) => {
                self.view.history_recordings = recordings;
                self.view.history_scroll = 0.0;
                self.view.rename = None;
                if recordings {
                    self.view.recordings = history::recordings(&self.dir);
                }
                Ok(())
            }
            Msg::Rename(id, title) => {
                self.view.rename = Some((id, history::rename_field(&title)));
                Ok(())
            }
            Msg::RenameSave => match self.view.rename.take() {
                Some((id, field)) if !field.text().trim().is_empty() => self.conversation.rename(&id, field.text()),
                _ => Ok(()),
            },
            Msg::RenameCancel => {
                self.view.rename = None;
                Ok(())
            }
            Msg::OpenRecordings(id) => {
                self.view.history_open = false;
                self.wanted_recording = Some(id);
                uiloop::post(Event::OpenDialog(uiloop::Dialog::Recordings));
                Ok(())
            }
            Msg::Suggest(i) => {
                self.run_suggestion(i);
                Ok(())
            }
            Msg::HubChooseRates => {
                crate::shell::feature_marks::mark(&["hub:rates"]);
                self.view.hub.rates_choosing = !self.view.hub.rates_choosing;
                if !self.view.hub.rates_choosing {
                    for s in &mut self.view.hub.rate_select {
                        s.close();
                    }
                }
                Ok(())
            }
            Msg::HubChoosePlayer => {
                if self.view.hub.player_picker.open {
                    self.close_hub_player_chooser();
                } else {
                    self.open_hub_player_chooser(String::new());
                }
                Ok(())
            }
            Msg::HubPlayerPick(index) => {
                if let Some(player) = self.view.hub.player_picker.picked_app(index) {
                    if let Some(id) = self.view.hub.player_picker.icons.get(&player.target).copied() {
                        self.view.hub.player_icon = Some(id);
                        self.hub_player_worker.set_chosen_asked(Some(player.target.clone()));
                    } else {
                        self.view.hub.player_icon = None;
                        self.hub_player_worker.set_chosen_asked(None);
                    }
                    self.close_hub_player_chooser();
                    if let Err(e) = self.save_hub_player(echo_core::hub::PlayerChoice::App(player)) {
                        self.view.notice = e.to_string();
                    }
                }
                Ok(())
            }
            Msg::HubPlayerNothing => {
                self.close_hub_player_chooser();
                if let Err(e) = self.save_hub_player(echo_core::hub::PlayerChoice::Nothing) {
                    self.view.notice = e.to_string();
                }
                Ok(())
            }
            Msg::HubPlayerOther => {
                self.view.hub.player_picker.enter_other();
                Ok(())
            }
            Msg::HubPlayerBack => {
                self.view.hub.player_picker.back();
                Ok(())
            }
            Msg::HubPlayerClose => {
                self.close_hub_player_chooser();
                Ok(())
            }
            Msg::HubCustomize => {
                crate::shell::feature_marks::mark(&["hub:customize"]);
                self.view.hub.cancel_drag();
                self.view.hub.editing = !self.view.hub.editing;
                if !self.view.hub.editing {
                    self.view.hub.rates_choosing = false;
                    for s in &mut self.view.hub.rate_select {
                        s.close();
                    }
                }
                Ok(())
            }
            Msg::HubEdit(edit) => {
                if matches!(&edit, echo_core::hub::Edit::Add(id) if id == "downloads") {
                    crate::shell::feature_marks::mark(&["hub:downloads"]);
                }
                self.view.hub.cancel_drag();
                let mut cards = self.view.hub.cards.clone();
                echo_core::hub::edit(&mut cards, edit);
                if let Err(e) = self.save_hub_cards(cards) {
                    self.view.notice = e.to_string();
                }
                Ok(())
            }
            Msg::HubMedia(command) => {
                self.view.hub.media = Some(command);
                Ok(())
            }
            Msg::HubOpen(id) => {
                if id == "downloads" {
                    crate::shell::feature_marks::mark(&["hub:downloads"]);
                }
                if id == "music" {
                    if self.view.hub.music.is_none() {
                        match &self.view.hub.player {
                            echo_core::hub::PlayerChoice::Unset => self.open_hub_player_chooser(String::new()),
                            echo_core::hub::PlayerChoice::Nothing => {}
                            echo_core::hub::PlayerChoice::App(_) => self.view.hub.open = Some("music-launch"),
                        }
                    } else {
                        self.view.hub.open = Some("music-launch");
                    }
                } else {
                    self.view.hub.open = Some(id);
                }
                Ok(())
            }
            Msg::HubOpenDownload(index) => {
                crate::shell::feature_marks::mark(&["hub:downloads"]);
                if let Some(path) = self.view.hub.downloads.files.get(index).map(|f| f.path.clone()) {
                    let _ = std::thread::Builder::new().name("echo-hub-open-download".into()).spawn(move || {
                        let _ = echo_platform::downloads::open_file(&path);
                    });
                }
                Ok(())
            }
            Msg::OpenWidget(id) => {
                self.open_widget(id);
                Ok(())
            }
            Msg::Prompt(text) => {
                self.view.editor = echo_ui::EditorState::from_text(&text);
                self.submit();
                Ok(())
            }
            Msg::RemoveAttachment(i) => {
                if i < self.attachments.len() {
                    self.attachments.remove(i);
                    self.sync_thumbnails();
                }
                Ok(())
            }
            Msg::Copy(text) => {
                let secret = self.widgets.live.values().any(|w| w.secret().is_some_and(|s| text.contains(s)));
                if secret && std::env::var_os("ECHO_TEST").is_none() {
                    let _ = crate::shell::clip::copy_text(&text, true);
                } else {
                    copy(&text);
                }
                Ok(())
            }
            Msg::OpenLink(url) => {
                open_link(&url);
                Ok(())
            }
            Msg::ToEnd => {
                self.view.feed.scroll_to_end();
                Ok(())
            }
            Msg::Widget(id, cmd) => {
                self.press_widget(id, &cmd);
                Ok(())
            }
            Msg::ToggleSide(left) => {
                if self.view.side.is_some() && !self.view.panel.companion && self.view.side_left == left {
                    self.view.side = None;
                } else {
                    self.close_popups();
                    self.view.history_open = false;
                    self.view.panel.companion = false;
                    self.view.side_left = left;
                    if let Some(&tab) = self.view.panel.tabs(left).first() {
                        self.open_tab(tab);
                    }
                }
                Ok(())
            }
            Msg::Panel(action) => {
                self.panel_action(action);
                Ok(())
            }
        };
        if let Err(e) = result {
            warn!("chat: {e}");
            self.view.notice = e.to_string();
        }
        self.dirty = true;
    }

    /// Searches for what is typed; the old list stays until the answer comes.
    fn search_typed(&mut self) {
        let text = self.draft();
        if text == self.queried {
            return;
        }
        self.queried.clone_from(&text);
        self.asked += 1;
        self.view.selected = 0;
        if text.trim().is_empty() || text.contains('\n') || !self.attachments.is_empty() {
            self.answered = self.asked;
            self.view.suggestions = Suggestions::default();
            self.dirty = true;
            return;
        }
        if self.search.is_none() {
            self.search = Worker::start(&self.dir).map_err(|e| warn!("chat: search: {e}")).ok();
        }
        if let Some(search) = &self.search {
            let _ = search.tx.send(Search::Query(self.asked, text, self.look));
        }
    }

    fn search_replies(&mut self) {
        let Some(search) = &self.search else { return };
        for reply in search.rx.try_iter() {
            if reply.generation == self.asked {
                self.answered = reply.generation;
                if let Some(rows) = reply.rows {
                    self.view.suggestions = sections(&self.queried, rows);
                    self.view.selected = 0;
                    self.dirty = true;
                }
                self.dirty |= self.view.row_icons.add(reply.icons, &self.view.suggestions.rows);
            }
        }
    }

    /// Keys the open suggestion list takes before the field.
    fn suggestion_key(&mut self, k: KeyPress) -> bool {
        let count = self.view.suggestions.rows.len();
        match k.key {
            Key::Up => self.view.selected = (self.view.selected + count - 1) % count,
            Key::Down => self.view.selected = (self.view.selected + 1) % count,
            Key::Escape => self.view.dismissed = self.draft(),
            Key::Tab if !k.mods.shift => {
                if let Some(row) = self.view.suggestions.rows.get(self.view.selected) {
                    if let Some(text) = completion(&self.queried, row) {
                        self.view.editor = echo_ui::EditorState::from_text(&text);
                        self.search_typed();
                    }
                }
            }
            // A list that is behind the text is not obeyed.
            Key::Enter if !k.mods.shift && !k.mods.ctrl && self.answered == self.asked => {
                self.run_suggestion(self.view.selected);
            }
            _ => return false,
        }
        true
    }

    /// Up and Down walk the sent prompts when the caret has no row to go to.
    fn history_key(&mut self, k: KeyPress) -> bool {
        let focused = self.editor_id.is_some() && self.session.interaction.focus() == self.editor_id;
        if !focused || k.mods != Mods::default() {
            return false;
        }
        let (first, last) = self.caret_edges;
        let typed = self.draft();
        let text = PROMPTS.with_borrow_mut(|p| match k.key {
            Key::Up if first => p.previous(&typed).map(str::to_owned),
            Key::Down if last => p.next(&typed).map(str::to_owned),
            _ => None,
        });
        let Some(text) = text else { return false };
        self.view.editor = echo_ui::EditorState::from_text(&text);
        // The list must not open over the walk and take the arrows.
        self.view.dismissed = text;
        self.dirty = true;
        true
    }

    fn run_suggestion(&mut self, i: usize) {
        let Some(row) = self.view.suggestions.rows.get(i).cloned() else { return };
        let typed = self.draft();
        match row.intent {
            Intent::Ask(_) => self.submit(),
            Intent::Copy(value) => {
                PROMPTS.with_borrow_mut(|p| p.record(&typed));
                let line = format!("/calc {}", row.detail.trim_matches(['«', '»']));
                if row.detail.is_empty() || !self.submit_command(&line) {
                    copy(&value);
                }
            }
            Intent::Slash(command) if row.group != "Web" => {
                // Arguments already typed beat the bare command name.
                let line = if typed.starts_with(&command) { typed } else { command };
                self.view.editor = echo_ui::EditorState::from_text(&line);
                self.submit();
            }
            intent => {
                PROMPTS.with_borrow_mut(|p| p.record(&typed));
                self.launch(intent);
                self.view.editor = echo_ui::EditorState::new();
            }
        }
        self.search_typed();
        self.dirty = true;
    }

    /// Apps, aliases and links are opened by the search thread, as from Spotlight.
    fn launch(&mut self, intent: Intent) {
        if self.search.is_none() {
            self.search = Worker::start(&self.dir).map_err(|e| warn!("chat: search: {e}")).ok();
        }
        if let Some(search) = &self.search {
            let _ = search.tx.send(Search::Execute(intent, Operation::Open));
        }
    }

    fn pick_files(&mut self) {
        if self.picking.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("echo-chat-attach".into()).spawn(move || {
            let _ = tx.send(echo_platform::save_dialog::pick_open_paths());
            uiloop::post(Event::WorkerReady);
        });
        match spawned {
            Ok(_) => self.picking = Some(rx),
            Err(e) => self.view.notice = e.to_string(),
        }
    }

    fn files_picked(&mut self) {
        let Some(Ok(files)) = self.picking.as_ref().map(Receiver::try_recv) else { return };
        self.picking = None;
        if !files.is_empty() {
            self.attach(files);
        }
    }

    fn submit(&mut self) {
        PROMPTS.with_borrow_mut(|p| p.record(&self.draft()));
        self.send_draft();
    }

    fn send_draft(&mut self) {
        let text = self.draft();
        if text.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        if self.submit_command(&text) {
            return;
        }
        // A question while a recording is on screen goes to that recording's chat.
        if self.attachments.is_empty() {
            if let Err(e) = self.enter_recording_chat() {
                warn!("recording chat: {e}");
                self.view.notice = e.to_string();
                self.dirty = true;
                return;
            }
        }
        // Asking from the bar brings the conversation back.
        self.close_panels();
        self.view.side = None;
        match self.conversation.send(&text, std::mem::take(&mut self.attachments)) {
            Ok(()) => {
                self.sync_thumbnails();
                self.view.editor = echo_ui::EditorState::new();
                self.view.notice.clear();
                self.view.feed.scroll_to_end();
            }
            Err(e) => {
                warn!("chat: send: {e}");
                self.view.notice = e.to_string();
            }
        }
        self.dirty = true;
    }

    /// Makes the shown recording's chat the current one, when the panel shows one to ask about.
    fn enter_recording_chat(&mut self) -> std::io::Result<()> {
        let Some(page) = &mut self.view.recordings_page else { return Ok(()) };
        let Some(chat) = page.link_chat(&self.dir) else { return Ok(()) };
        self.conversation.reload_session(&chat?, true)?;
        self.view.selection = None;
        Ok(())
    }

    /// One pass: route the input, lay out what is visible, paint if the picture changed.
    fn render(&mut self, gfx: &Gfx, theme: &Theme, input: Input) {
        if let Err(e) = self.try_render(gfx, theme, input) {
            warn!("chat: paint: {e}");
        }
    }

    fn try_render(&mut self, gfx: &Gfx, theme: &Theme, mut input: Input) -> Result<()> {
        let theme = &style::chat_theme(theme);
        if !self.hub_visible() || self.view.quick.is_some() || self.view.history_open || self.view.models_open {
            self.view.hub.cancel_drag();
        }
        // A click or a change can require one more pass; never loop further than that.
        for _ in 0..3 {
            self.dirty = false;
            if input.pointer.is_none() {
                input.pointer = self.pointer;
            }
            let mut frame = perf::Frame::start("chat");
            let size = self.size();
            let (now, zone) = clock();
            // Tooltips are timed; a redraw without input must not restart the clock at zero.
            input.time_ms = self.started.elapsed().as_millis() as u64;
            if self.spinner_turns() {
                self.view.models.spin = super::models::spin_at(input.time_ms);
            }
            let events = self.session.step(&input);
            let mut canvas =
                MeasureCanvas { record: RecordingCanvas::new(), dwrite: gfx.dwrite(), widths: &mut self.widths };
            let settings_open = self.view.settings.is_some();
            let data = data(&self.conversation, &self.widgets.live, &self.attachments, now, zone);
            self.view.prepare(&data, size, theme, &mut canvas);
            if let Some(f) = &mut frame {
                f.lap("build");
            }
            let mut painted = view::Painted::default();
            let bounds = Rect::new(0.0, 0.0, size.0, size.1);
            self.session.paint(&mut canvas, theme, self.scale, &input, &events, bounds, |ui| {
                painted = self.view.view(ui, &data);
            });
            if let (Some((_, text)), Some(at)) = (self.session.tooltip.visible(), input.pointer) {
                view::paint_tooltip(&mut canvas, theme, at, size, text);
            }
            if let Some(f) = &mut frame {
                f.lap("record");
                f.add(format_args!("settings={settings_open} wheel={} ops={}", input.wheel.y, canvas.record.ops.len()));
            }
            let mut commands = Vec::new();
            if let Some(panel) = &mut self.view.quick {
                let alias_effects = panel.take_effects();
                // A clicked row is typed into the chat, not run behind its back.
                for effect in &alias_effects {
                    if let AliasEffect::SendToChat(line) = effect {
                        commands.push(line.clone());
                    }
                }
                if !alias_effects.is_empty() {
                    let mut close = false;
                    let mut reloaded = None;
                    self.alias_host.dispatch(&self.dir, alias_effects, panel, &mut close, &mut reloaded);
                    if let Some(list) = reloaded {
                        AliasHost::sync_custom_icons(
                            &list,
                            panel,
                            &mut self.alias_images,
                            &mut self.next_alias_image,
                            0x8100_0000,
                        );
                    }
                    if close {
                        self.view.quick = None;
                    }
                    self.dirty = true;
                }
            }
            let record = canvas.record;
            for line in commands {
                self.run_slash(&line);
                self.run_todo();
            }
            self.plan_tooltip();
            self.editor_id = painted.editor.response.id;
            self.caret_edges = (painted.editor.at_first_row, painted.editor.at_last_row);
            self.dirty |= painted.again || painted.editor.changed;
            self.ime_position(painted.editor.caret_rect);
            let zone = painted.drag_zone;
            let zone_bottom = zone.bottom();
            DRAG_ZONE.set((host::px_rect(zone, self.scale), self.scale));
            CURSOR.with(|c| {
                let hit = input.pointer.and_then(|p| {
                    self.session
                        .frame()
                        .hits
                        .iter()
                        .rev()
                        .find(|h| h.rect.contains(p) && h.clip.is_none_or(|c| c.contains(p)))
                });
                c.set(hit.map_or(Cursor::Arrow, |h| h.cursor));
            });
            if painted.close_settings {
                self.close_settings();
                self.dirty = true;
            }
            if painted.close_recordings {
                self.close_recordings();
            }
            if let Some((id, title)) = painted.history.renamed {
                self.view.rename = None;
                if let Err(e) = self.conversation.rename(&id, &title) {
                    warn!("chat: rename: {e}");
                }
                self.dirty = true;
            }
            if let Some(query) = painted.history.search {
                let ids = self.conversation.search(&query).unwrap_or_else(|e| {
                    warn!("chat: search: {e}");
                    Default::default()
                });
                self.view.history_found = Some((query, ids));
                self.view.history_scroll = 0.0;
                self.dirty = true;
            }
            if let Some(expression) = painted.drawer.calc {
                self.calculate(&expression);
            }
            if let Some(query) = painted.drawer.find {
                self.find_files(query);
            }
            for action in painted.drawer.todo {
                self.panel_action(action);
            }
            if painted.drawer.sudoku_changed {
                crate::shell::widgets::sudoku::save(&self.dir, &self.view.sudoku);
            }
            if let Some(query) = painted.drawer.map_geocode {
                self.map_host.geocode(query);
            }
            if !painted.drawer.map_tiles.is_empty() {
                self.map_host.request_tiles(painted.drawer.map_tiles, &self.view.map.core);
            }
            if let Some(url) = painted.drawer.open_url {
                open_link(&url);
            }
            // Tab inside the recording options: the same for them.
            if input.keys.iter().any(|k| k.key == Key::Tab) {
                let focus = self.session.interaction.focus();
                let rect = self.session.frame().hits.iter().find(|h| Some(h.id) == focus).map(|h| h.rect);
                if let (Some(page), Some(rect)) = (&mut self.view.recordings_page, rect) {
                    self.dirty |= page.scroll_into_view(rect);
                }
            }
            if self.hub_visible() && input.keys.iter().any(|k| k.key == Key::Tab) {
                let focus = self.session.interaction.focus();
                if let Some(hit) = self.session.frame().hits.iter().find(|h| Some(h.id) == focus) {
                    let viewport = self.view.hub.viewport;
                    if hit.clip == Some(viewport) {
                        let delta = if hit.rect.y < viewport.y {
                            hit.rect.y - viewport.y
                        } else if hit.rect.bottom() > viewport.bottom() {
                            hit.rect.bottom() - viewport.bottom()
                        } else {
                            0.0
                        };
                        if delta != 0.0 {
                            self.view.hub.offset = (self.view.hub.offset + delta).clamp(0.0, self.view.hub.max_scroll);
                            self.dirty = true;
                        }
                    }
                }
            }
            // Tab moves focus inside the settings: scroll it into view.
            if settings_open && input.keys.iter().any(|k| k.key == Key::Tab) {
                let focus = self.session.interaction.focus();
                let rect = self.session.frame().hits.iter().find(|h| Some(h.id) == focus).map(|h| h.rect);
                if let (Some(page), Some(rect)) = (&mut self.view.settings, rect) {
                    self.dirty |= page.scroll_into_view(rect);
                }
            }
            let holes: Vec<RECT> = self
                .session
                .frame()
                .hits
                .iter()
                .filter(|h| h.rect.y < zone_bottom)
                .map(|h| host::px_rect(h.rect, self.scale))
                .collect();
            HOLES.set(holes);
            let capturing = self.view.settings.as_ref().is_some_and(|p| p.capturing());
            if CAPTURING.replace(capturing) != capturing {
                echo_platform::keys::suspend(capturing);
            }
            if let Some(text) = painted.editor.copied {
                copy(&text);
            }
            if painted.editor.submitted {
                self.submit();
            }
            if let Some(choice) = self.view.hub.pending_rates.take() {
                if let Err(e) = self.save_hub_rates(choice) {
                    self.view.notice = e.to_string();
                }
            }
            if let Some(cards) = self.view.hub.pending_order.take() {
                if let Err(e) = self.save_hub_cards(cards) {
                    self.view.hub.configure(&self.conversation.settings);
                    self.view.notice = e.to_string();
                }
                self.dirty = true;
            }
            let mut clicked = false;
            for event in events {
                if let echo_ui::Event::Click { action: Some(action), keyboard, .. } = event {
                    self.act(action);
                    clicked |= !keyboard;
                }
            }
            // Typing goes on after a mouse click on a button.
            if let Some(id) = self
                .editor_id
                // The recordings keep the focus where it was clicked, for their arrow keys.
                .filter(|_| clicked && self.view.settings.is_none() && self.view.recordings_page.is_none())
                .filter(|_| {
                    self.view.side.is_none()
                        && self.view.quick.is_none()
                        && !self.view.hub.player_picker.open
                        && !self.view.hub.rates_choosing
                })
            {
                self.session.focus(id);
            }
            if !self.visible {
                return Ok(());
            }
            self.search_typed();
            if !self.dirty {
                let ms = widgets::now_ms();
                let sudoku_running = matches!(self.view.side, Some(PanelTab::Sudoku))
                    && !self.view.sudoku.paused
                    && !self.view.sudoku.won;
                if sudoku_running {
                    if self.sudoku_next_tick.is_none() {
                        self.sudoku_next_tick = Some(Instant::now() + Duration::from_secs(1));
                    }
                } else {
                    self.sudoku_next_tick = None;
                }
                let mut tick = self.shown_widgets().filter_map(|w| w.tick_every(ms)).min();
                if let Some(next) = self.sudoku_next_tick {
                    let d = next.saturating_duration_since(Instant::now());
                    tick = Some(tick.map_or(d, |t| t.min(d)));
                }
                self.tick_at = tick.map(|d| Instant::now() + d);
                if let Some(f) = &mut frame {
                    f.lap("handle");
                }
                let (painted, resized) = self.present(gfx, theme, size, record.ops)?;
                if let Some(f) = &mut frame {
                    f.lap("paint");
                    f.add(format_args!("surface={painted} resized={resized}"));
                }
                crate::shell::uia::publish(self.hwnd, &self.session, self.scale, "Echo");
                if let Some(f) = &mut frame {
                    f.lap("uia");
                }
                self.drawn_at = Instant::now();
                return Ok(());
            }
            input = Input::default().at_time(input.time_ms);
        }
        self.dirty = false;
        Ok(())
    }

    /// Wakes once when the tooltip is due, and once more when it should go away.
    fn plan_tooltip(&mut self) {
        let hover = self
            .session
            .interaction
            .hovered()
            .filter(|id| self.session.frame().hit(*id).is_some_and(|h| h.tooltip.is_some()));
        let tip = (hover, self.session.tooltip.visible().is_some());
        if tip != self.tip {
            self.tip = tip;
            let wait = if tip.1 { echo_ui::TOOLTIP_MAX_MS } else { echo_ui::TOOLTIP_DELAY_MS };
            // A little late rather than early: an early wake would not show it.
            self.tip_at = hover.map(|_| Instant::now() + Duration::from_millis(wait + 20));
        }
    }

    fn ime_position(&self, caret: Rect) {
        // SAFETY: candidate coordinates are client px; the borrowed context is released here.
        unsafe {
            let context = ImmGetContext(self.hwnd);
            if !context.0.is_null() {
                let form = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT { x: (caret.x * self.scale) as i32, y: (caret.bottom() * self.scale) as i32 },
                    ..Default::default()
                };
                let _ = ImmSetCandidateWindow(context, &form);
                let _ = ImmReleaseContext(self.hwnd, context);
            }
        }
    }

    /// Draws what changed; returns how much that was and whether the surface is new.
    fn present(
        &mut self,
        gfx: &Gfx,
        theme: &Theme,
        size: (f32, f32),
        mut ops: Vec<echo_ui::DrawOp>,
    ) -> Result<(Repaint, bool)> {
        let hub_parts = if self.hub_visible() && !ops.iter().any(|op| matches!(op, echo_ui::DrawOp::Blur { .. })) {
            let (base, cards, over) = super::hub_layers::split(&ops, &self.view.hub.layers, self.view.hub.viewport);
            ops = base;
            Some((cards, over))
        } else {
            None
        };
        if hub_parts.is_none() {
            if let Some(layers) = self.hub_layers.take() {
                layers.remove(&self.visual)?;
            }
        }
        // The settings body moves as layers of its own.
        let spec = self.view.settings.as_ref().and_then(|page| page.scroll_spec(theme));
        let list = spec.and_then(|spec| scroll_layer::split(&ops, &spec).map(|s| (spec, s)));
        // A blur reads what lies under it, which a layer above does not have.
        let list = list.filter(|(_, s)| !s.over.iter().any(|op| matches!(op, echo_ui::DrawOp::Blur { .. })));
        let list = list.map(|(spec, s)| {
            ops = s.base;
            (spec, (s.content, visible_ops(s.over)))
        });
        let ops = visible_ops(ops);
        let px = echo_gfx::metrics::surface_px(size.0, size.1, self.scale);
        let fresh = self.surface.as_ref().is_none_or(|s| s.size_px() != px || s.is_stale(gfx));
        if fresh {
            self.surface = Some(Surface::new(gfx, size.0, size.1, self.scale)?);
        }
        let mut painted = Repaint::Skipped;
        if list.is_none() {
            self.drop_scroller()?;
        }
        let unchanged = !fresh && ops == self.drawn.ops;
        if unchanged && list.is_none() && hub_parts.is_none() {
            return Ok((painted, false));
        }
        if let Some(surface) = &mut self.surface {
            let mut images = self.alias_images.clone();
            images.extend(self.thumb_images.iter().map(|(id, img)| (*id, img.clone())));
            images.extend(self.screen_image.iter().cloned());
            images.extend(self.view.row_icons.images.iter().map(|(id, img)| (*id, img.clone())));
            for (k, v) in &self.map_images {
                images.insert(*k, v.clone());
            }
            for (k, v) in self.hub_player_worker.images() {
                images.insert(*k, v.clone());
            }
            if let Some(page) = &self.view.settings {
                images.extend(page.player_images());
            }
            painted = self.drawn.paint(gfx, surface, size, ops, &images, fresh)?;
            if fresh {
                self.visual.SetBrush(&surface.brush(gfx)?)?;
                self.visual.cast::<Visual>()?.SetSize(Vector2 { X: px.0 as f32, Y: px.1 as f32 })?;
            }
            if let Some(parts) = hub_parts {
                let layer = match self.hub_layers.take() {
                    Some(layer) => layer,
                    None => super::hub_layers::Cards::new(gfx, &self.visual)?,
                };
                self.hub_layers.insert(layer).sync(
                    gfx,
                    self.view.hub.viewport,
                    self.view.hub.offset,
                    self.scale,
                    self.view.hub.spring,
                    parts,
                    size,
                    &images,
                )?;
            }
            if let Some((spec, parts)) = list {
                let layer = match self.scroller.take() {
                    Some(layer) => layer,
                    None => ScrollLayer::new(gfx, &self.visual)?,
                };
                self.scroller.insert(layer).sync(gfx, spec, parts, size, self.scale, &images)?;
            }
        }
        Ok((painted, fresh))
    }

    fn drop_scroller(&mut self) -> Result<()> {
        if self.scroller.take().is_some() {
            self.visual.Children()?.RemoveAll()?;
            self.hub_layers = None;
        }
        Ok(())
    }
}

/// Only where the pointer is and how far the wheel turned.
fn pointer_only(input: &Input) -> bool {
    input.pointer.is_some()
        && input.keys.is_empty()
        && input.text.is_empty()
        && input.ime.is_empty()
        && input.paste.is_none()
        && [Button::Left, Button::Right, Button::Middle]
            .into_iter()
            .all(|b| !input.pressed(b) && !input.released(b) && !input.is_down(b))
}

/// Neighbouring pointer and wheel messages become one: the last place, the whole turn.
fn merge_pointer(events: &mut VecDeque<WindowEvent>) {
    let mut out: VecDeque<WindowEvent> = VecDeque::with_capacity(events.len());
    for event in events.drain(..) {
        match (out.back_mut(), event) {
            (Some(WindowEvent::Input(last)), WindowEvent::Input(mut next))
                if pointer_only(last) && pointer_only(&next) =>
            {
                next.wheel.x += last.wheel.x;
                next.wheel.y += last.wheel.y;
                *last = next;
            }
            (_, event) => out.push_back(event),
        }
    }
    *events = out;
}

fn load_thumbnail(path: &Path) -> Option<echo_gfx::Image> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ATTACHMENT_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let img = echo_gfx::Image::decode(&bytes, Some(36)).ok()?;
    let (iw, ih) = img.size();
    if iw == 0 || ih == 0 {
        return None;
    }
    if iw <= 64 && ih <= 64 {
        return Some(img);
    }
    let scale = (36.0 / iw as f32).max(36.0 / ih as f32);
    let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
    let dest = echo_gfx::Rect::new((36.0 - dw) / 2.0, (36.0 - dh) / 2.0, dw, dh);
    let raster = echo_gfx::render_raster(36.0, 36.0, 1.0, None, |p| p.draw_image(&img, dest, 1.0)).ok()?;
    Some(echo_gfx::Image::from_pbgra(raster.w, raster.h, raster.pbgra))
}

/// What Tab puts into the field for a row.
fn completion(typed: &str, row: &Row) -> Option<String> {
    match &row.intent {
        Intent::Copy(value) => Some(value.clone()),
        Intent::Ask(_) => None,
        _ if typed.starts_with('/') => Some(format!("{} ", row.title)),
        Intent::Target(_) if row.group != "Web" => Some(row.title.clone()),
        Intent::Tool(_) => Some(row.title.clone()),
        _ => None,
    }
}

fn copy(text: &str) {
    if std::env::var_os("ECHO_TEST").is_none() {
        if let Err(e) = echo_platform::screen::set_clipboard_text(text) {
            warn!("chat: copy: {e}");
        }
    }
}

/// Model output is untrusted: only web and mail links leave the window.
fn open_link(url: &str) {
    let lower = url.to_ascii_lowercase();
    if ["https://", "http://", "mailto:"].iter().any(|p| lower.starts_with(p)) {
        if let Err(e) = echo_platform::launcher::open(url, "", None, false) {
            warn!("chat: link: {e}");
        }
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        crate::shell::widgets::sudoku::save(&self.dir, &self.view.sudoku);
        self._drop = None;
        // SAFETY: owned window, original UI thread.
        let _ = unsafe { DestroyWindow(self.hwnd) };
        EVENTS.with(|q| q.borrow_mut().clear());
    }
}

#[cfg(test)]
#[path = "recordings_tests.rs"]
mod recordings_tests;

#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;

#[cfg(test)]
mod pointer_tests {
    use super::*;

    #[test]
    fn neighbouring_pointer_messages_become_one() {
        let at = |x: f32, wheel: f32| WindowEvent::Input(Input::at(Point::new(x, 1.0)).with_wheel(0.0, wheel));
        let click = WindowEvent::Input(Input::at(Point::new(3.0, 1.0)).press(Button::Left));
        let mut events = VecDeque::from([at(1.0, 1.0), at(2.0, 1.0), click, at(4.0, 0.0), at(5.0, -1.0)]);
        merge_pointer(&mut events);
        let seen: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                WindowEvent::Input(i) => Some((i.pointer.map_or(0.0, |p| p.x), i.wheel.y)),
                _ => None,
            })
            .collect();
        assert_eq!(seen, [(2.0, 2.0), (3.0, 0.0), (5.0, -1.0)]);
    }

    #[test]
    fn news_message_topic_and_refresh_act_only_on_that_message() {
        use crate::shell::chat::news::NewsViewState;
        use crate::shell::chat::provider::fake::FakeProvider;
        use crate::shell::widgets::Backend;
        use echo_core::widgets::{Effect as WidgetEffect, Load, NewsArticle, NewsData, Update};
        use echo_platform::exec::AbortHandle;
        use std::sync::{Arc, Mutex};

        struct FakeNewsBackend {
            seen: Arc<Mutex<Vec<(String, bool)>>>,
        }
        impl Backend for FakeNewsBackend {
            fn run(&self, effect: WidgetEffect, _abort: &AbortHandle, emit: &dyn Fn(Update)) {
                if let WidgetEffect::News { topic, force } = effect {
                    self.seen.lock().unwrap().push((topic.clone(), force));
                    emit(Update::News(Ok(NewsData {
                        topic: topic.clone(),
                        stale: false,
                        articles: vec![NewsArticle {
                            title: format!("Updated {topic} ({force})"),
                            link: "https://example.com".into(),
                            source: "Test".into(),
                            pub_date: "now".into(),
                            description: String::new(),
                        }],
                    })));
                }
            }
        }

        let dir = std::env::temp_dir().join(format!("echo-news-msg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let factory: super::provider::Factory =
            Arc::new(|_, _| Ok(Arc::new(FakeProvider { chunks: vec![], delay: Duration::from_millis(1), fail: None })));
        let mut conv = Conversation::open(&dir, Settings::default(), factory).unwrap();
        let m1_id = conv
            .add_widget(
                "/news it",
                &Widget::News {
                    topic: "it".into(),
                    state: Load::Ready(NewsData { topic: "it".into(), stale: false, articles: vec![] }),
                },
            )
            .unwrap();
        let m2_id = conv
            .add_widget(
                "/news science",
                &Widget::News {
                    topic: "science".into(),
                    state: Load::Ready(NewsData { topic: "science".into(), stale: false, articles: vec![] }),
                },
            )
            .unwrap();

        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut widgets = Widgets {
            live: HashMap::from([(
                SideTab::News.id().to_owned(),
                Widget::News {
                    topic: "gaming".into(),
                    state: Load::Ready(NewsData { topic: "gaming".into(), stale: false, articles: vec![] }),
                },
            )]),
            sessions: HashMap::new(),
            runner: Runner::new(Arc::new(FakeNewsBackend { seen: seen.clone() })),
        };
        let mut news_states = HashMap::from([
            (m1_id.clone(), {
                let mut s = NewsViewState::default();
                s.scroll.set_extent(500.0, 200.0);
                s.scroll.scroll_to(120.0);
                s
            }),
            (m2_id.clone(), {
                let mut s = NewsViewState::default();
                s.scroll.set_extent(500.0, 200.0);
                s.scroll.scroll_to(80.0);
                s
            }),
        ]);

        widgets.press(&m1_id, &Cmd::NewsTopic("ai".into()), &mut conv, &mut news_states);
        assert_eq!(news_states[&m1_id].scroll.offset(), 0.0);
        assert_eq!(news_states[&m2_id].scroll.offset(), 80.0);

        let start = Instant::now();
        while !widgets.poll_updates(&mut conv) {
            assert!(start.elapsed() < Duration::from_secs(5), "news topic update timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*seen.lock().unwrap(), [("ai".into(), false)]);
        match widgets.live.get(&m1_id) {
            Some(Widget::News { topic, state: Load::Ready(d) }) => {
                assert_eq!(topic, "ai");
                assert_eq!(d.articles[0].title, "Updated ai (false)");
            }
            other => panic!("unexpected m1 widget: {other:?}"),
        }
        assert!(matches!(
            widgets.live.get(SideTab::News.id()),
            Some(Widget::News { topic, .. }) if topic == "gaming"
        ));

        widgets.press(&m1_id, &Cmd::Refresh, &mut conv, &mut news_states);
        while !widgets.poll_updates(&mut conv) {
            assert!(start.elapsed() < Duration::from_secs(5), "news refresh update timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*seen.lock().unwrap(), [("ai".into(), false), ("ai".into(), true)]);
        let saved_m2 = conv.messages().find(|m| m.id == m2_id).unwrap();
        let decoded_m2: Widget = serde_json::from_str(&saved_m2.content).unwrap();
        assert!(matches!(decoded_m2, Widget::News { topic, .. } if topic == "science"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
