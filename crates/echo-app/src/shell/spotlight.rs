//! Spotlight's precreated window and shared live/offscreen view.
use super::{
    canvas::{replay, MeasuredCanvas, PainterCanvas},
    pill_window::ChatHandoff,
    row_icons::{Look, RowIcons},
    spotlight_worker::{ExecOutcome, Operation, Request, Worker},
    widgets::{self, view as card, Runner, TimerRequest},
};
use echo_core::{
    app_menu,
    apps::Identity,
    blur_hide::{BlurHide, Front, Now, TYPING_GRACE},
    commands::config::CommandsConfig,
    i18n::{language, tr, Language},
    settings_store,
    slash::{self, RecordAction, SlashCommand},
    spotlight::{is_pinnable_row, Intent, Row},
    textbox::TextBox,
    widgets::{Cmd, Widget},
};
use echo_gfx::windows::Win32::Foundation::POINT;
use echo_gfx::windows::Win32::UI::Input::Ime::*;
use echo_gfx::{
    windows::{
        core::{w, Result},
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Controls::WM_MOUSELEAVE,
                Input::KeyboardAndMouse::{GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
                WindowsAndMessaging::*,
            },
        },
    },
    Gfx, Glass, Surface, WindowTarget,
};
use echo_platform::{
    uiloop::{self, Event},
    warn,
    windows::info,
};
use echo_ui::{Button, Cursor, Input, Key, KeyPress, Mods, Point, Rect, Role, Session, Spec, TextOpts, Theme, Ui};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use windows_numerics::Vector2;

pub const WIDTH: f32 = 640.0;
pub const HEIGHT: f32 = 640.0;
const ROW_H: f32 = 52.0;
/// Side of a row's icon.
pub const ICON: f32 = 24.0;
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Pick(usize),
    Action(Operation),
    Widget(Cmd),
    CopyWidget,
    OpenInChat,
    ClearWidget,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LiveWidget {
    pub prompt: String,
    pub widget: Widget,
    pub scroll: f32,
}
#[derive(Default)]
pub struct State {
    pub text: TextBox,
    pub rows: Vec<Row>,
    /// Freed with the rest when the window closes.
    pub icons: RowIcons,
    pub selected: usize,
    pub offset: f32,
    pub menu: bool,
    pub pin_menu: Option<bool>,
    pub widget: Option<LiveWidget>,
    /// The arrows moved the selection last: a screen reader follows it instead of the field.
    pub arrowed: bool,
}
fn header_button(ui: &mut Ui<'_, Msg>, rect: Rect, text: &str, msg: Msg) {
    let t = ui.theme();
    let id = ui.make_id(text);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, text, msg));
    ui.fill(rect, t.radius_md, if r.hovered { t.fill_hover } else { t.fill });
    ui.stroke(rect, t.radius_md, 1.0, t.border);
    let w = ui.measure(text, &t.font_caption).x.min(rect.w - 8.0);
    let inner = Rect::new(rect.x + (rect.w - w) / 2.0, rect.y, w + 1.0, rect.h);
    ui.draw_text(text, inner, &t.font_caption, t.text, TextOpts { ellipsis: true, ..TextOpts::default() });
    if r.focused {
        ui.stroke(rect, t.radius_md, 2.0, t.accent);
    }
}
pub fn view(ui: &mut Ui<'_, Msg>, state: &mut State) -> echo_ui::FieldResponse {
    let t = ui.theme().clone();
    let bounds = ui.remaining();
    ui.set_static_carets(true);
    ui.glyph('\u{E721}', Rect::new(20.0, 19.0, 24.0, 34.0), t.text_dim);
    let field = ui.text_field_at(
        Rect::new(54.0, 14.0, bounds.w - 115.0, 44.0),
        tr("Search"),
        &mut state.text,
        tr("Search apps, files, commands…"),
    );
    if state.widget.is_none() {
        if let Some(id) = field.response.id {
            ui.request_focus(id);
        }
    }
    ui.draw_text("Esc", Rect::new(bounds.w - 51.0, 27.0, 34.0, 20.0), &t.font_caption, t.text_dim, TextOpts::default());
    ui.line(Point::new(16.0, 72.0), Point::new(bounds.w - 16.0, 72.0), 1.0, t.border);
    let viewport = Rect::new(12.0, 82.0, bounds.w - 24.0, bounds.h - 126.0);
    if let Some(live) = &mut state.widget {
        let (back_w, copy_w, chat_w) = (76.0, 84.0, 126.0);
        let chat_r = Rect::new(bounds.w - 20.0 - chat_w, 82.0, chat_w, 28.0);
        let copy_r = Rect::new(chat_r.x - 8.0 - copy_w, 82.0, copy_w, 28.0);
        let back_r = Rect::new(copy_r.x - 8.0 - back_w, 82.0, back_w, 28.0);
        ui.draw_text(
            &live.prompt,
            Rect::new(20.0, 82.0, back_r.x - 28.0, 28.0),
            &t.font_caption,
            t.text_dim,
            TextOpts { ellipsis: true, ..TextOpts::default() },
        );
        header_button(ui, back_r, tr("Back"), Msg::ClearWidget);
        header_button(ui, copy_r, tr("Copy"), Msg::CopyWidget);
        header_button(ui, chat_r, tr("Open in chat"), Msg::OpenInChat);
        let shown = live.widget.card(widgets::now_ms());
        let card_h = card::height(&shown);
        let card_top = 118.0;
        let card_view = Rect::new(20.0, card_top, bounds.w - 40.0, (viewport.bottom() - card_top).max(60.0));
        let max_scroll = (card_h - card_view.h).max(0.0);
        live.scroll = live.scroll.clamp(0.0, max_scroll);
        let paint_area = Rect::new(card_view.x, card_top - live.scroll, card_view.w, card_h);
        ui.clip(card_view, 0.0, |ui| card::paint(ui, &shown, paint_area, Msg::Widget));
        ui.line(Point::new(16.0, bounds.h - 36.0), Point::new(bounds.w - 16.0, bounds.h - 36.0), 1.0, t.border);
        ui.draw_text(
            tr("Esc Back   Wheel Scroll"),
            Rect::new(24.0, bounds.h - 28.0, bounds.w - 48.0, 20.0),
            &t.font_caption,
            t.text_dim,
            TextOpts::default(),
        );
        return field;
    }
    let mut y = viewport.y - state.offset;
    let mut group = "";
    ui.clip(viewport, 0.0, |ui| {
        for (i, row) in state.rows.iter().enumerate() {
            if row.group != group {
                group = row.group;
                ui.draw_text(
                    tr(group),
                    Rect::new(24.0, y + 4.0, 580.0, 20.0),
                    &t.font_caption,
                    t.text_dim,
                    TextOpts::default(),
                );
                y += 28.0;
            }
            let rect = Rect::new(12.0, y, bounds.w - 24.0, ROW_H);
            if rect.bottom() >= viewport.y && rect.y < viewport.bottom() {
                let id = ui.make_id(&("result", i));
                let mut spec = Spec::clickable(Role::ListItem, &row.title, Msg::Pick(i));
                spec.selected = i == state.selected;
                let r = ui.widget(id, rect, spec);
                if i == state.selected || r.hovered {
                    ui.fill(rect, t.radius_md, if i == state.selected { t.selected } else { t.hover });
                }
                let tool = match row.intent {
                    Intent::Tool(id) => echo_core::system_tools::by_id(id),
                    _ => None,
                };
                let glyph = match row.group {
                    "Apps" => '\u{E71D}',
                    "Files" => '\u{E8A5}',
                    "Aliases and projects" => '\u{E8B7}',
                    "Ask Echo" => '\u{E8F2}',
                    "Web" => '\u{E774}',
                    _ => '\u{E756}',
                };
                match state.icons.of(row) {
                    Some(image) => ui.image(image, Rect::new(28.0, y + 14.0, ICON, ICON)),
                    None => ui.glyph(tool.map_or(glyph, |t| t.glyph), Rect::new(26.0, y + 12.0, 28.0, 28.0), t.accent),
                }
                ui.draw_text(
                    tr(&row.title),
                    Rect::new(68.0, y + 5.0, bounds.w - 105.0, 23.0),
                    &t.font_body,
                    t.text,
                    TextOpts::default(),
                );
                ui.draw_text(
                    &row.detail,
                    Rect::new(68.0, y + 29.0, bounds.w - 105.0, 18.0),
                    &t.font_caption,
                    t.text_dim,
                    TextOpts::default(),
                );
            }
            y += ROW_H;
        }
    });
    let max_offset = (y + state.offset - viewport.bottom()).max(0.0);
    state.offset = state.offset.clamp(0.0, max_offset);
    if state.rows.is_empty() {
        ui.draw_text(
            tr("Type to search"),
            Rect::new(24.0, 103.0, bounds.w - 48.0, 28.0),
            &t.font_body,
            t.text_dim,
            TextOpts::default(),
        );
    }
    ui.line(Point::new(16.0, bounds.h - 36.0), Point::new(bounds.w - 16.0, bounds.h - 36.0), 1.0, t.border);
    ui.draw_text(
        tr("↑ ↓ Select   Enter Open   Shift+F10 Actions"),
        Rect::new(24.0, bounds.h - 28.0, bounds.w - 48.0, 20.0),
        &t.font_caption,
        t.text_dim,
        TextOpts::default(),
    );
    if state.menu {
        let mut actions = vec![
            ("Open", Operation::Open),
            ("Run as administrator", Operation::Admin),
            ("Show in Explorer", Operation::Reveal),
            ("Copy path", Operation::Copy),
            ("Open with", Operation::OpenWith),
        ];
        if let Some(pinned) = state.pin_menu {
            let item = if pinned { ("Unpin from bar", Operation::Unpin) } else { ("Pin to bar", Operation::Pin) };
            actions.insert(3, item);
        }
        let rect = Rect::new(bounds.w - 240.0, 92.0, 220.0, 13.0 + actions.len() as f32 * 35.0);
        ui.modal(rect, tr("Commands"));
        ui.fill(rect, t.radius_md, t.popup_solid);
        ui.stroke(rect, t.radius_md, 1.0, t.border);
        for (i, (label, op)) in actions.into_iter().enumerate() {
            let r = Rect::new(rect.x + 6.0, rect.y + 6.0 + i as f32 * 35.0, rect.w - 12.0, 35.0);
            let id = ui.make_id(&("action", i));
            if i == 0 {
                ui.request_focus(id);
            }
            let response = ui.widget(id, r, Spec::clickable(Role::Button, tr(label), Msg::Action(op)));
            if response.hovered || response.focused {
                ui.fill(r, t.radius_sm, t.selected);
            }
            ui.draw_text(
                tr(label),
                Rect::new(r.x + 10.0, r.y, r.w - 20.0, r.h),
                &t.font_body,
                t.text,
                TextOpts::default(),
            );
        }
    }
    field
}

/// Raw events of a focusable text window; the pill input shares them.
pub(super) enum WindowEvent {
    Input(Input),
    Close,
    /// Another window took the focus, perhaps for a moment.
    Blur,
    Menu(Option<Point>),
    /// A screen reader selected the row at this point, client pixels.
    Select(Point),
    /// The pointer left the window.
    Leave,
}
thread_local! {
    static EVENTS: RefCell<VecDeque<(isize, WindowEvent)>> = const { RefCell::new(VecDeque::new()) };
    /// Over which window the pointer is not an arrow now.
    static CURSOR: Cell<(isize, Cursor)> = const { Cell::new((0, Cursor::Arrow)) };
    static HIGH_SURROGATE: RefCell<Option<u16>> = const { RefCell::new(None) };
}
fn post(hwnd: HWND, event: WindowEvent) {
    EVENTS.with(|q| q.borrow_mut().push_back((hwnd.0 as isize, event)));
    uiloop::post(Event::WorkerReady);
}

/// The pointer over a window of this procedure from now on.
pub(super) fn set_cursor(hwnd: HWND, cursor: Cursor) {
    let new = (hwnd.0 as isize, cursor);
    if CURSOR.with(|c| c.replace(new)) != new && !echo_platform::quiet::quiet() {
        show_cursor(cursor);
    }
}

fn show_cursor(cursor: Cursor) {
    let id = match cursor {
        Cursor::IBeam => IDC_IBEAM,
        Cursor::Hand => IDC_HAND,
        _ => IDC_ARROW,
    };
    // SAFETY: loads and sets a shared system cursor.
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, id) {
            SetCursor(Some(cursor));
        }
    }
}

/// Takes the queued events of one window, leaving the others.
pub(super) fn take_events(hwnd: HWND) -> Vec<WindowEvent> {
    EVENTS.with(|q| {
        let mut q = q.borrow_mut();
        let (mine, rest): (VecDeque<_>, VecDeque<_>) =
            std::mem::take(&mut *q).into_iter().partition(|(w, _)| *w == hwnd.0 as isize);
        *q = rest;
        mine.into_iter().map(|(_, e)| e).collect()
    })
}
fn mods() -> Mods {
    // SAFETY: reads the current thread's key state only.
    unsafe { Mods { shift: GetKeyState(0x10) < 0, ctrl: GetKeyState(0x11) < 0, alt: GetKeyState(0x12) < 0 } }
}
pub(super) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_GETOBJECT => {
            if let Some(result) = super::uia::get_object(hwnd, wp, lp) {
                return result;
            }
        }
        WM_DESTROY => super::uia::remove(hwnd),
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            let (window, cursor) = CURSOR.with(Cell::get);
            if window == hwnd.0 as isize && cursor != Cursor::Arrow {
                show_cursor(cursor);
                return LRESULT(1);
            }
        }
        super::uia::SELECT_ROW => {
            let p = Point::new((lp.0 as i16) as f32, ((lp.0 >> 16) as i16) as f32);
            post(hwnd, WindowEvent::Select(p));
            return LRESULT(0);
        }
        WM_IME_STARTCOMPOSITION => {
            post(
                hwnd,
                WindowEvent::Input(Input::default().with_ime(echo_ui::Ime::Update { text: String::new(), cursor: 0 })),
            );
            return LRESULT(0);
        }
        WM_IME_COMPOSITION => {
            // SAFETY: the context is borrowed from this HWND and released before returning.
            unsafe {
                let context = ImmGetContext(hwnd);
                if !context.0.is_null() {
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
                        let read =
                            ImmGetCompositionStringW(context, flag, Some(buffer.as_mut_ptr().cast()), bytes as u32);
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
                    post(hwnd, WindowEvent::Input(input));
                }
            }
            return LRESULT(0);
        }
        WM_IME_ENDCOMPOSITION => {
            post(hwnd, WindowEvent::Input(Input::default().with_ime(echo_ui::Ime::Cancel)));
            return LRESULT(0);
        }
        // SAFETY: reads the style of the window being clicked. The pill's panel over an inline
        // field must not take the bar's keyboard.
        WM_MOUSEACTIVATE if unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_NOACTIVATE.0 as isize != 0 => {
            return LRESULT(MA_NOACTIVATE as isize)
        }
        WM_CLOSE => {
            post(hwnd, WindowEvent::Close);
            return LRESULT(0);
        }
        WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => post(hwnd, WindowEvent::Blur),
        WM_KEYDOWN => {
            let key = match wp.0 {
                0x1b => Some(Key::Escape),
                0x09 => Some(Key::Tab),
                0x0d => Some(Key::Enter),
                0x26 => Some(Key::Up),
                0x28 => Some(Key::Down),
                0x25 => Some(Key::Left),
                0x27 => Some(Key::Right),
                0x24 => Some(Key::Home),
                0x23 => Some(Key::End),
                0x08 => Some(Key::Backspace),
                0x2e => Some(Key::Delete),
                0x21 => Some(Key::PageUp),
                0x22 => Some(Key::PageDown),
                0x79 if mods().shift => {
                    post(hwnd, WindowEvent::Menu(None));
                    None
                }
                k @ 0x41..=0x5a => char::from_u32(k as u32).map(Key::Char),
                _ => None,
            };
            if let Some(key) = key {
                let mut input = Input::default().with_key(KeyPress { key, mods: mods() });
                if key == Key::Char('V') && input.keys[0].mods.ctrl {
                    input.paste = echo_platform::screen::get_clipboard_text().ok().flatten();
                }
                post(hwnd, WindowEvent::Input(input));
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            let text = HIGH_SURROGATE.with(|pending| {
                let mut pending = pending.borrow_mut();
                if (0xd800..=0xdbff).contains(&unit) {
                    *pending = Some(unit);
                    return None;
                }
                let units = pending.take().map_or_else(|| vec![unit], |high| vec![high, unit]);
                Some(String::from_utf16_lossy(&units))
            });
            if let Some(text) = text.filter(|s| !s.chars().any(char::is_control)) {
                post(hwnd, WindowEvent::Input(Input::default().with_text(&text)));
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            post(hwnd, WindowEvent::Menu(Some(Point::new((lp.0 as i16) as f32, ((lp.0 >> 16) as i16) as f32))));
            return LRESULT(0);
        }
        // Shift+F10 and the menu key; the right button is handled above.
        WM_CONTEXTMENU if lp.0 == -1 => {
            post(hwnd, WindowEvent::Menu(None));
            return LRESULT(0);
        }
        WM_MOUSELEAVE => post(hwnd, WindowEvent::Leave),
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
            if msg == WM_MOUSEMOVE {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: valid struct for this window.
                let _ = unsafe { TrackMouseEvent(&mut track) };
            }
            let p = Point::new((lp.0 as i16) as f32, ((lp.0 >> 16) as i16) as f32);
            let input = Input::at(p);
            post(
                hwnd,
                WindowEvent::Input(match msg {
                    WM_LBUTTONDOWN => input.press(Button::Left),
                    WM_LBUTTONUP => input.release(Button::Left),
                    _ => input,
                }),
            );
        }
        WM_MOUSEWHEEL => {
            post(hwnd, WindowEvent::Input(Input::default().with_wheel(0.0, ((wp.0 >> 16) as i16) as f32 / 120.0)))
        }
        _ => {}
    }
    // SAFETY: forwards messages not consumed above to the standard window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

pub struct Spotlight {
    dir: PathBuf,
    pinned: Vec<Identity>,
    surface: Option<Surface>,
    glass: Glass,
    target: WindowTarget,
    hwnd: HWND,
    state: State,
    session: Session<Msg>,
    worker: Worker,
    runner: Runner,
    widget_id: u64,
    ask: Option<String>,
    chat_handoff: Option<ChatHandoff>,
    chat_command: Option<String>,
    open_settings: bool,
    record_action: Option<(RecordAction, String)>,
    settings_changed: bool,
    generation: u64,
    pub visible: bool,
    blur: BlurHide,
    born: Instant,
    scale: f32,
    look: Look,
    compact: bool,
    dirty: bool,
    ops: Vec<echo_ui::DrawOp>,
    told_arrowed: bool,
    appearance: echo_gfx::Appearance,
    monitor: Option<echo_platform::monitors::Monitor>,
}
fn new_glass(gfx: &Gfx, target: &WindowTarget, theme: &Theme) -> Result<Glass> {
    let style = super::look::glass_style(theme, 0.88);
    Glass::new(gfx, target.root(), style, echo_gfx::Rect::new(0.0, 0.0, WIDTH, HEIGHT), 16.0, 1.0)
}
fn builtin_commands_list() -> Rc<[SlashCommand]> {
    thread_local! {
        static LIST: RefCell<CommandList> = const { RefCell::new(CommandList(None)) };
    }
    let commands = slash::builtin_commands();
    LIST.with_borrow_mut(|list| {
        list.get(commands, language(), || slash::full_catalog(Some(commands), Default::default()))
    })
}

/// The command list of one whitelist in one language: built again when `commands.yaml` or the
/// interface language changes. A whitelist is never freed, so its address names it.
struct CommandList(Option<Built>);

/// The whitelist's address and the language a list was built for, and the list.
type Built = ((usize, Language), Rc<[SlashCommand]>);

impl CommandList {
    fn get(
        &mut self,
        commands: &'static CommandsConfig,
        language: Language,
        build: impl FnOnce() -> Vec<SlashCommand>,
    ) -> Rc<[SlashCommand]> {
        let key = (std::ptr::from_ref(commands) as usize, language);
        match &self.0 {
            Some((built, list)) if *built == key => list.clone(),
            _ => {
                let list: Rc<[SlashCommand]> = build().into();
                self.0 = Some((key, list.clone()));
                list
            }
        }
    }
}
fn complete_row(row: &Row) -> Option<String> {
    match &row.intent {
        Intent::Slash(cmd) if cmd.starts_with('/') && !cmd.contains(char::is_whitespace) => Some(format!("{cmd} ")),
        Intent::Alias(alias) => Some(format!("/{alias} ")),
        _ => None,
    }
}

/// Monitor for an opening of Spotlight: a bar click uses its screen without replacing the default.
fn pick_monitor<T: Copy>(default: Option<T>, override_monitor: Option<T>) -> Option<T> {
    override_monitor.or(default)
}

impl Spotlight {
    pub fn new(
        gfx: &Gfx,
        theme: &Theme,
        dir: &Path,
        compact: bool,
        monitor: Option<echo_platform::monitors::Monitor>,
    ) -> Result<Self> {
        // SAFETY: static class and a top-level popup owned and destroyed on this thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("Echo.Spotlight"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST,
                w!("Echo.Spotlight"),
                w!("Echo"),
                WS_POPUP,
                0,
                0,
                WIDTH as i32,
                HEIGHT as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let target = WindowTarget::new(gfx, hwnd, true)?;
        echo_gfx::enable_host_backdrop(hwnd)?;
        let glass = new_glass(gfx, &target, theme)?;
        let worker = Worker::start(dir).map_err(|_| echo_gfx::windows::core::Error::from_thread())?;
        let appearance = echo_gfx::Appearance::new(|| uiloop::post(Event::SystemChanged))?;
        let s = Self {
            dir: dir.to_owned(),
            pinned: Vec::new(),
            surface: None,
            glass,
            target,
            hwnd,
            state: State::default(),
            session: Session::new(),
            worker,
            runner: Runner::reloading(dir),
            widget_id: 0,
            ask: None,
            chat_handoff: None,
            chat_command: None,
            open_settings: false,
            record_action: None,
            settings_changed: false,
            generation: 0,
            visible: false,
            blur: BlurHide::new(TYPING_GRACE),
            born: Instant::now(),
            scale: 1.0,
            look: Look::new(ICON, 1.0, theme),
            compact,
            dirty: true,
            ops: Vec::new(),
            told_arrowed: false,
            appearance,
            monitor,
        };

        Ok(s)
    }
    pub fn toggle(
        &mut self,
        gfx: &Gfx,
        theme: &Theme,
        started: Instant,
        monitor: Option<echo_platform::monitors::Monitor>,
    ) {
        if self.visible {
            self.close();
            return;
        }
        let Some(m) = pick_monitor(self.monitor, monitor) else {
            return;
        };
        self.scale = echo_gfx::metrics::dpi_scale(m.dpi);
        self.look = Look::new(ICON, self.scale, theme);
        let (w, h) = ((WIDTH * self.scale) as i32, (HEIGHT * self.scale) as i32);
        let x = m.work.left + (m.work.width() - w) / 2;
        let y =
            m.work.top + if self.compact { (m.work.height() as f32 * 0.30) as i32 } else { (m.work.height() - h) / 2 };
        self.visible = true;
        self.blur = BlurHide::new(TYPING_GRACE);
        self.dirty = true;
        self.query();
        // SAFETY: the popup belongs to this thread; showing never hides or alters the taskbar.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y.min(m.work.bottom - h).max(m.work.top),
                w,
                h,
                SWP_NOACTIVATE,
            );
        }
        if let Err(e) = self.paint(gfx, theme, Input::default()) {
            warn!("Spotlight paint: {e}");
        }
        // SAFETY: a hotkey grants foreground activation; ECHO_TEST preserves the user's focus.
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if std::env::var_os("ECHO_TEST").is_some() { SW_SHOWNOACTIVATE } else { SW_SHOW },
            );
            if std::env::var_os("ECHO_TEST").is_none() {
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
        echo_platform::info!("spotlight-open-ms={}", started.elapsed().as_millis());
        if let Err(e) = super::screen::on_commit(gfx, move || {
            echo_platform::info!("spotlight-present-ms={}", started.elapsed().as_millis())
        }) {
            warn!("Spotlight open commit: {e}");
        }
    }
    pub fn close(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.generation = self.generation.wrapping_add(1);
        self.widget_id = self.widget_id.wrapping_add(1);
        // SAFETY: hiding our own window does not change any external window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        let _ = self.target.root().Children().and_then(|c| c.RemoveAll());
        let _ = self.glass.content().Children().and_then(|c| c.RemoveAll());
        self.surface = None;
        self.ops.clear();
        self.state = State::default();
        self.session = Session::new();
        let _ = self.worker.tx.send(Request::Close);
        uiloop::post(Event::SpotlightClosed);
    }
    fn clear_widget(&mut self) {
        if self.state.widget.take().is_some() {
            self.widget_id = self.widget_id.wrapping_add(1);
            self.dirty = true;
        }
    }
    fn replace_query(&mut self, text: &str) {
        self.clear_widget();
        self.state.text = TextBox::from_text(text);
        self.state.rows.clear();
        self.state.selected = 0;
        self.state.offset = 0.0;
        self.state.menu = false;
        self.state.pin_menu = None;
        self.state.arrowed = false;
        self.query();
        self.dirty = true;
    }
    fn query(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        let _ = self.worker.tx.send(Request::Query(self.generation, self.state.text.text().into(), self.look));
    }
    pub fn refresh_files(&mut self) {
        if self.visible {
            self.query();
        }
    }
    pub fn appearance_changed(&mut self) {
        self.dirty = true;
        // The rows on screen may be in the old language.
        self.refresh_files();
    }
    /// Closes and rebuilds the glass: its brushes hold the theme's colours.
    pub fn set_theme(&mut self, gfx: &Gfx, theme: &Theme) -> Result<()> {
        self.close();
        self.glass = new_glass(gfx, &self.target, theme)?;
        Ok(())
    }
    pub fn set_monitor(&mut self, monitor: Option<echo_platform::monitors::Monitor>) {
        self.close();
        self.monitor = monitor;
    }
    pub fn set_pinned(&mut self, pinned: Vec<Identity>) {
        self.pinned = pinned;
    }
    fn row_pin_state(&self) -> Option<bool> {
        let row = self.state.rows.get(self.state.selected)?;
        if !is_pinnable_row(row) {
            return None;
        }
        let Intent::Target(target) = &row.intent else {
            return None;
        };
        let pin = echo_platform::windows::pins::pin_from_target(target, &row.title)?;
        let layout = settings_store::load(&self.dir).0.bar_layout;
        Some(app_menu::is_app_pinned(&self.pinned, &layout, &pin.identity))
    }
    /// The query of a picked "Ask Echo" row.
    pub fn take_ask(&mut self) -> Option<String> {
        self.ask.take()
    }
    pub fn take_chat_handoff(&mut self) -> Option<ChatHandoff> {
        self.chat_handoff.take()
    }
    pub fn take_chat_command(&mut self) -> Option<String> {
        self.chat_command.take()
    }
    pub fn take_open_settings(&mut self) -> bool {
        std::mem::take(&mut self.open_settings)
    }
    pub fn take_record(&mut self) -> Option<(RecordAction, String)> {
        self.record_action.take()
    }
    /// The window while it is open.
    pub fn open_id(&self) -> Option<isize> {
        self.visible.then_some(self.hwnd.0 as isize)
    }
    pub fn take_settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_changed)
    }
    pub fn take_timer_requests(&mut self) -> Vec<TimerRequest> {
        std::mem::take(&mut self.runner.timers)
    }
    pub fn next_deadline(&self) -> Option<Duration> {
        if !self.visible {
            return None;
        }
        [self.widget_tick(), self.blur.wait(self.born.elapsed())].into_iter().flatten().min()
    }
    fn widget_tick(&self) -> Option<Duration> {
        self.state.widget.as_ref()?.widget.tick_every(widgets::now_ms())
    }
    /// Closes once another window has the focus for good; Win+Space and back is not that.
    fn follow_focus(&mut self, front: Front, at: Duration) {
        if self.blur.step(Now { allowed: self.visible, front, minimized: false, held: false }, at) {
            self.close();
        }
    }
    fn execute(&mut self, op: Operation) {
        let Some(row) = self.state.rows.get(self.state.selected) else {
            if op == Operation::Open {
                let trimmed = self.state.text.text().trim().to_string();
                if trimmed.starts_with('/') {
                    if slash::needs_args(&trimmed, &builtin_commands_list()) {
                        self.replace_query(&format!("{trimmed} "));
                    } else {
                        let _ = self.worker.tx.send(Request::Execute(Intent::Slash(trimmed), op));
                    }
                }
            }
            return;
        };
        let intent = if matches!(op, Operation::Copy | Operation::Reveal | Operation::OpenWith) {
            let Some(path) = &row.path else {
                self.state.menu = false;
                self.state.pin_menu = None;
                self.dirty = true;
                return;
            };
            Intent::Target(path.clone())
        } else {
            row.intent.clone()
        };
        if op == Operation::Open {
            if let Intent::Slash(ref cmd) = intent {
                if slash::needs_args(cmd, &builtin_commands_list()) {
                    self.replace_query(&format!("{} ", cmd.trim()));
                    return;
                }
            }
        }
        match intent {
            Intent::Ask(prompt) => {
                self.close();
                self.ask = Some(prompt);
            }
            Intent::Slash(_) | Intent::Alias(_) if op == Operation::Open => {
                let _ = self.worker.tx.send(Request::Execute(intent, op));
            }
            intent => {
                self.close();
                let _ = self.worker.tx.send(Request::Execute(intent, op));
            }
        }
    }
    pub fn update(&mut self, gfx: &Gfx, theme: &Theme) {
        if self.visible && self.surface.as_ref().is_some_and(|s| s.is_stale(gfx)) {
            self.dirty = true;
        }
        for reply in self.worker.rx.try_iter() {
            if self.visible && reply.generation == self.generation {
                if let Some(rows) = reply.rows {
                    self.state.rows = rows;
                    self.state.selected = 0;
                    self.state.offset = 0.0;
                    self.dirty = true;
                }
                self.dirty |= self.state.icons.add(reply.icons, &self.state.rows);
            }
        }
        let outcomes: Vec<_> = self.worker.outcomes.try_iter().collect();
        for outcome in outcomes {
            match outcome {
                ExecOutcome::Close => self.close(),
                ExecOutcome::SettingsChanged => {
                    self.settings_changed = true;
                    self.close();
                }
                ExecOutcome::Widget { prompt, widget, effect, settings_changed } if self.visible => {
                    if settings_changed {
                        self.settings_changed = true;
                    }
                    self.widget_id = self.widget_id.wrapping_add(1);
                    if let Some(effect) = effect {
                        self.runner.perform(&self.widget_id.to_string(), effect);
                    }
                    self.state.widget = Some(LiveWidget { prompt, widget: *widget, scroll: 0.0 });
                    self.dirty = true;
                }
                ExecOutcome::Widget { .. } => {}
                ExecOutcome::Ask(prompt) => {
                    self.close();
                    self.ask = Some(prompt);
                }
                ExecOutcome::ChatCommand(cmd) => {
                    self.close();
                    self.chat_command = Some(cmd);
                }
                ExecOutcome::OpenSettings => {
                    self.close();
                    self.open_settings = true;
                }
                ExecOutcome::Record { action, arg } => {
                    self.close();
                    self.record_action = Some((action, arg));
                }
            }
        }
        let current_id = self.widget_id.to_string();
        for (id, update) in self.runner.poll() {
            if id == current_id {
                if let Some(live) = &mut self.state.widget {
                    live.widget.apply(update);
                    self.dirty = true;
                }
            }
        }
        self.dirty |= self.visible && self.widget_tick().is_some();
        for e in take_events(self.hwnd) {
            if !self.visible {
                continue;
            }
            match e {
                WindowEvent::Close => self.close(),
                WindowEvent::Blur => self.blur.left(),
                WindowEvent::Leave => {}
                WindowEvent::Select(point) => {
                    let point = Point::new(point.x / self.scale, point.y / self.scale);
                    if let Some(Msg::Pick(i)) = self.session.frame().hit_test(point).and_then(|h| h.action.as_ref()) {
                        self.state.selected = *i;
                        self.state.arrowed = true;
                        self.dirty = true;
                    }
                }
                WindowEvent::Menu(point) => {
                    if let Some(point) = point {
                        let point = Point::new(point.x / self.scale, point.y / self.scale);
                        if let Some(Msg::Pick(i)) = self
                            .session
                            .frame()
                            .hits
                            .iter()
                            .rev()
                            .find(|h| h.rect.contains(point) && h.clip.is_none_or(|c| c.contains(point)))
                            .and_then(|h| h.action.as_ref())
                        {
                            self.state.selected = *i;
                        }
                    }
                    self.state.menu = !self.state.menu;
                    self.state.pin_menu = if self.state.menu { self.row_pin_state() } else { None };
                    self.dirty = true;
                }
                WindowEvent::Input(mut input) => {
                    if self.state.menu {
                        for key in &mut input.keys {
                            if matches!(key.key, Key::Up | Key::Down) {
                                key.mods.shift = key.key == Key::Up;
                                key.key = Key::Tab;
                            }
                        }
                    }
                    if let Some(p) = &mut input.pointer {
                        p.x /= self.scale;
                        p.y /= self.scale;
                    }
                    if let Some(k) = input.keys.first().filter(|_| self.state.text.composition_cursor().is_none()) {
                        match k.key {
                            Key::Escape => {
                                if self.state.menu {
                                    self.state.menu = false;
                                    self.state.pin_menu = None;
                                    self.dirty = true;
                                } else if self.state.widget.is_some() {
                                    self.clear_widget();
                                } else {
                                    self.close();
                                }
                                continue;
                            }
                            Key::Tab
                                if !self.state.menu && self.state.widget.is_none() && !k.mods.shift && !k.mods.ctrl =>
                            {
                                if let Some(completed) = self.state.rows.get(self.state.selected).and_then(complete_row)
                                {
                                    self.replace_query(&completed);
                                }
                                continue;
                            }
                            Key::Enter if !self.state.menu && self.state.widget.is_none() => {
                                self.execute(if k.mods.ctrl && k.mods.shift {
                                    Operation::Admin
                                } else {
                                    Operation::Open
                                });
                                continue;
                            }
                            Key::Up | Key::Down | Key::PageUp | Key::PageDown
                                if !self.state.menu && self.state.widget.is_none() =>
                            {
                                if let Some(to) =
                                    echo_ui::list_key(Some(self.state.selected), k.key, self.state.rows.len(), 5)
                                {
                                    self.state.selected = to;
                                    self.state.arrowed = true;
                                    self.reveal_selection();
                                    self.dirty = true;
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    if let Some(live) = &mut self.state.widget {
                        live.scroll = (live.scroll - input.wheel.y * 40.0).max(0.0);
                    } else {
                        self.state.offset = (self.state.offset - input.wheel.y * ROW_H).max(0.0);
                    }
                    if let Err(e) = self.paint(gfx, theme, input) {
                        warn!("Spotlight input: {e}");
                    }
                }
            }
        }
        if self.visible {
            let id = info::foreground();
            let front = match () {
                () if id == self.hwnd.0 as usize as u64 => Front::Here,
                () if info::is_language_picker(id) => Front::Picker,
                // It pastes back into this field.
                () if info::is_clipboard_popup(id) => Front::Ours,
                () => Front::Other,
            };
            self.follow_focus(front, self.born.elapsed());
        }
        if self.visible && self.dirty {
            if let Err(e) = self.paint(gfx, theme, Input::default()) {
                warn!("Spotlight paint: {e}");
            }
        }
    }
    fn reveal_selection(&mut self) {
        let mut top = 0.0;
        let mut group = "";
        for (i, row) in self.state.rows.iter().enumerate() {
            if row.group != group {
                top += 28.0;
                group = row.group;
            }
            if i == self.state.selected {
                self.state.offset = self.state.offset.min(top).max(top + ROW_H - (HEIGHT - 126.0));
                break;
            }
            top += ROW_H;
        }
        self.state.offset = self.state.offset.max(0.0);
    }
    fn paint(&mut self, gfx: &Gfx, theme: &Theme, input: Input) -> Result<()> {
        self.dirty = false;
        self.glass.set_transparency(self.appearance.transparency_enabled())?;
        self.glass.on_devices_changed(gfx)?;
        let before = self.state.text.text().to_owned();
        let events = self.session.step(&input);
        if !self.state.menu {
            for event in &events {
                if let echo_ui::Event::FocusChanged { to: Some(id), .. } = event {
                    if let Some(Msg::Pick(i)) =
                        self.session.frame().hits.iter().find(|h| h.id == *id).and_then(|h| h.action.as_ref())
                    {
                        self.state.selected = *i;
                    }
                }
            }
        }
        let mut canvas = MeasuredCanvas::new(gfx);
        let mut copied = None;
        let mut caret = Rect::default();
        self.session.paint(&mut canvas, theme, self.scale, &input, &events, Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
            let field = view(ui, &mut self.state);
            copied = field.copied;
            caret = field.caret_rect;
        });
        // SAFETY: candidate coordinates are client pixels; the borrowed context is released here.
        unsafe {
            let context = ImmGetContext(self.hwnd);
            if !context.0.is_null() {
                let _ = ImmSetCandidateWindow(
                    context,
                    &CANDIDATEFORM {
                        dwIndex: 0,
                        dwStyle: CFS_CANDIDATEPOS,
                        ptCurrentPos: POINT {
                            x: (caret.x * self.scale) as i32,
                            y: (caret.bottom() * self.scale) as i32,
                        },
                        ..Default::default()
                    },
                );
                let _ = ImmReleaseContext(self.hwnd, context);
            }
        }
        if let Some(text) = copied {
            if std::env::var_os("ECHO_TEST").is_none() {
                let _ = echo_platform::screen::set_clipboard_text(&text);
            }
        }
        if before != self.state.text.text() {
            self.clear_widget();
            self.state.rows.clear();
            self.state.selected = 0;
            self.state.offset = 0.0;
            self.state.menu = false;
            self.state.pin_menu = None;
            self.state.arrowed = false;
            self.query();
            self.dirty = true;
        }
        for e in events {
            if let echo_ui::Event::Click { action: Some(a), .. } = e {
                match a {
                    Msg::Pick(i) => {
                        self.state.selected = i;
                        self.execute(Operation::Open);
                    }
                    Msg::Action(op) => self.execute(op),
                    Msg::Widget(Cmd::OpenTab(tab)) => {
                        if let Some(live) = &self.state.widget {
                            let line = live.widget.tab_command(&tab);
                            self.close();
                            self.chat_command = Some(line);
                        }
                    }
                    Msg::Widget(cmd) => {
                        if let Some(live) = &mut self.state.widget {
                            if let Some(effect) = live.widget.press(&cmd, widgets::now_ms()) {
                                self.runner.perform(&self.widget_id.to_string(), effect);
                            }
                            self.dirty = true;
                        }
                    }
                    Msg::CopyWidget => {
                        if let Some(live) = &self.state.widget {
                            let summary = live.widget.summary(widgets::now_ms());
                            if std::env::var_os("ECHO_TEST").is_none() {
                                let _ = super::clip::copy_text(&summary, live.widget.secret().is_some());
                            }
                        }
                    }
                    Msg::OpenInChat => {
                        if let Some(live) = &self.state.widget {
                            let answer = live.widget.summary(widgets::now_ms());
                            let prompt = live.prompt.clone();
                            self.close();
                            self.chat_handoff = Some(ChatHandoff { prompt, answer });
                        }
                    }
                    Msg::ClearWidget => self.clear_widget(),
                }
            }
        }
        if !self.visible {
            return Ok(());
        }
        let size = echo_gfx::metrics::surface_px(WIDTH, HEIGHT, self.scale);
        let same = canvas.rec.ops == self.ops
            && self.surface.as_ref().is_some_and(|s| s.size_px() == size && !s.is_stale(gfx));
        // Screen readers hear of a new picture, and of the arrows even when nothing moved.
        if !same || self.told_arrowed != self.state.arrowed {
            self.told_arrowed = self.state.arrowed;
            let tree = super::uia_surfaces::spotlight_tree(&self.session, &self.state);
            let how = super::uia::Behaviour { select_rows: true, ..Default::default() };
            super::uia::publish_tree(self.hwnd, tree, self.scale, how);
        }
        if same {
            return Ok(());
        }
        let ops = canvas.rec.ops;
        self.ops = ops.clone();
        if self.surface.as_ref().is_none_or(|s| s.size_px() != size || s.is_stale(gfx)) {
            self.surface = Some(Surface::new(gfx, WIDTH, HEIGHT, self.scale)?);
        }
        // A closed window releases its visual tree; reconnect the lightweight glass on open.
        self.target.root().Children()?.RemoveAll()?;
        self.target.root().Children()?.InsertAtTop(self.glass.visual())?;
        self.glass.put(echo_gfx::Rect::new(0.0, 0.0, WIDTH * self.scale, HEIGHT * self.scale), 16.0 * self.scale)?;
        if let Some(surface) = &mut self.surface {
            let images = self.state.icons.images.clone();
            surface.paint(gfx, move |p| {
                p.clear();
                let mut c = PainterCanvas::new(p).with_images(&images);
                replay(&ops, &mut c);
                c.error.map_or(Ok(()), Err)
            })?;
            self.glass.content().Children()?.RemoveAll()?;
            let visual = gfx.compositor().CreateSpriteVisual()?;
            visual.SetBrush(&surface.brush(gfx)?)?;
            visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            self.glass.content().Children()?.InsertAtTop(&visual)?;
        }
        Ok(())
    }
}
impl Drop for Spotlight {
    fn drop(&mut self) {
        self.close();
        // SAFETY: owned window, original UI thread.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod command_list_tests {
    use super::*;

    #[test]
    fn the_command_list_follows_the_whitelist_and_the_language() {
        let builtin: &'static CommandsConfig = Box::leak(Box::new(CommandsConfig::builtin()));
        let edited: &'static CommandsConfig = Box::leak(Box::new(CommandsConfig::builtin()));
        let mut list = CommandList(None);
        let mut built = 0;
        let mut ask = |commands, language| {
            list.get(commands, language, || {
                built += 1;
                Vec::new()
            });
            built
        };
        assert_eq!(ask(builtin, Language::En), 1);
        assert_eq!(ask(builtin, Language::En), 1);
        assert_eq!(ask(builtin, Language::Uk), 2);
        assert_eq!(ask(edited, Language::Uk), 3);
        assert_eq!(ask(edited, Language::Uk), 3);
    }
}

/// Needs the hidden desktop: Spotlight is a real window.
#[cfg(test)]
mod icon_tests {
    use super::super::memory_bench::{private_mb, pump};
    use super::*;
    use echo_core::spotlight::RowIcon;

    const TYPES: [&str; 20] = [
        "pdf", "docx", "xlsx", "pptx", "txt", "md", "png", "jpg", "svg", "mp3", "mp4", "mkv", "zip", "7z", "html",
        "json", "iso", "msi", "bat", "none",
    ];

    struct Rig(Gfx, Theme, Spotlight, std::path::PathBuf);
    impl Rig {
        fn new(name: &str) -> Option<Rig> {
            if std::env::var_os("ECHO_TEST").is_none() {
                eprintln!("skipped: needs the hidden desktop and ECHO_TEST=1");
                return None;
            }
            let dir = std::env::temp_dir().join(format!("echo-spotlight-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (gfx, theme) = (Gfx::new().expect("gfx"), Theme::dark());
            let monitor = echo_platform::monitors::enumerate().into_iter().find(|m| m.primary);
            let mut s = Spotlight::new(&gfx, &theme, &dir, false, monitor).expect("spotlight");
            // Files of our own, not those of this PC.
            let files = dir.join("files");
            for ext in TYPES {
                for name in ["one", "two", "three"] {
                    std::fs::create_dir_all(files.join(format!("{name} {ext} folder"))).unwrap();
                    std::fs::write(files.join(format!("{name} {ext}.{ext}")), b"x").unwrap();
                }
            }
            s.worker = Worker::searching(&dir, move || vec![files.clone()]).expect("worker");
            Some(Rig(gfx, theme, s, dir))
        }
        /// Updates until `done`, at most a minute.
        fn wait(&mut self, done: impl Fn(&State) -> bool) {
            let began = Instant::now();
            while !done(&self.2.state) {
                assert!(began.elapsed() < Duration::from_secs(60), "no answer");
                std::thread::sleep(Duration::from_millis(5));
                self.2.update(&self.0, &self.1);
            }
        }
    }
    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.3);
        }
    }

    #[test]
    fn late_icons_of_an_old_query_are_dropped_and_closing_frees_the_rest() {
        let Some(mut rig) = Rig::new("icons") else { return };
        rig.2.toggle(&rig.0, &rig.1, Instant::now(), None);
        let (replies, rx) = std::sync::mpsc::channel();
        rig.2.worker.rx = rx;
        let icon = |kind: &str| {
            let b = echo_platform::icons::IconBitmap { width: 1, height: 1, bgra: vec![255; 4] };
            vec![(RowIcon::Type(kind.into()), std::sync::Arc::new(b))]
        };
        let row = Row {
            title: "a.txt".into(),
            detail: String::new(),
            group: "Files",
            intent: Intent::Copy(String::new()),
            path: None,
            icon: Some(RowIcon::Type(".txt".into())),
        };
        let generation = rig.2.generation;
        let reply = |generation, rows, icons| super::super::spotlight_worker::Reply { generation, rows, icons };
        let picture = |s: &Spotlight| {
            s.ops.iter().find_map(|op| match op {
                echo_ui::DrawOp::Image { rect, .. } => Some(*rect),
                _ => None,
            })
        };
        replies.send(reply(generation, Some(vec![row]), Vec::new())).unwrap();
        rig.2.update(&rig.0, &rig.1);
        rig.2.state.selected = 0;
        assert_eq!(picture(&rig.2), None, "the glyph first");
        replies.send(reply(generation - 1, None, icon(".txt"))).unwrap();
        rig.2.update(&rig.0, &rig.1);
        assert!(rig.2.state.icons.images.is_empty(), "an old query's icon");
        replies.send(reply(generation, None, icon(".txt"))).unwrap();
        rig.2.update(&rig.0, &rig.1);
        assert_eq!(rig.2.state.rows.len(), 1, "icons alone leave the rows");
        assert_eq!(picture(&rig.2).map(|r| (r.w, r.h)), Some((ICON, ICON)));
        rig.2.close();
        assert!(rig.2.state.icons.images.is_empty());
    }

    /// Icons of the apps of this PC and of made-up files of many types; prints counts only.
    #[test]
    #[ignore = "measurement; needs a desktop of its own"]
    fn icon_memory_bench() {
        let mut rig = Rig::new("icon-memory").expect("run on the hidden desktop with ECHO_TEST=1");
        let mb = |rig: &Rig| {
            echo_gfx::release_thread_caches();
            rig.0.trim();
            pump();
            private_mb()
        };
        println!("window made {:.1} MB", mb(&rig));
        for round in 1..=4 {
            rig.2.toggle(&rig.0, &rig.1, Instant::now(), None);
            rig.2.state.text = TextBox::from_text("/");
            rig.2.query();
            rig.wait(|s| s.rows.first().is_some_and(|r| r.title.starts_with('/')));
            println!("round {round}: list of commands {:.1} MB", mb(&rig));
            let (mut slowest, mut seen) = (0, 0);
            let letters = "abcdefghijklmnoprstuvw".chars();
            let pairs = letters.flat_map(|a| ["a", "e", "o"].map(|b| format!("{a}{b}")));
            for query in pairs.chain(TYPES.map(String::from)) {
                rig.2.state.text = TextBox::from_text(&query);
                rig.2.state.rows.clear();
                let began = Instant::now();
                rig.2.query();
                rig.wait(|s| !s.rows.is_empty());
                slowest = slowest.max(began.elapsed().as_millis());
                let settled = Instant::now();
                while settled.elapsed() < Duration::from_millis(if round == 1 { 200 } else { 60 }) {
                    std::thread::sleep(Duration::from_millis(5));
                    rig.2.update(&rig.0, &rig.1);
                }
                seen += rig.2.state.rows.iter().filter(|r| rig.2.state.icons.of(r).is_some()).count();
            }
            let held = rig.2.state.icons.images.len();
            let open = private_mb();
            rig.2.close();
            std::thread::sleep(Duration::from_millis(200));
            println!(
                "round {round}: 86 queries, {seen} rows with icons, {held} held, slowest rows {slowest} ms, open {open:.1} MB, closed {:.1} MB",
                mb(&rig)
            );
        }
    }
}

/// Needs the hidden desktop: Spotlight is a real window.
#[cfg(test)]
mod focus_tests {
    use super::*;

    #[test]
    fn switching_the_input_language_keeps_spotlight_and_leaving_closes_it() {
        if std::env::var_os("ECHO_TEST").is_none() {
            eprintln!("skipped: needs the hidden desktop and ECHO_TEST=1");
            return;
        }
        let dir = std::env::temp_dir().join(format!("echo-spotlight-focus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (gfx, theme) = (Gfx::new().expect("gfx"), Theme::dark());
        let monitor = echo_platform::monitors::enumerate().into_iter().find(|m| m.primary);
        let mut s = Spotlight::new(&gfx, &theme, &dir, false, monitor).expect("spotlight");
        s.toggle(&gfx, &theme, Instant::now(), None);
        let ms = Duration::from_millis;
        s.state.text = TextBox::from_text("wea");
        // SAFETY: what Windows sends when the picker takes the focus, to our own window.
        unsafe { proc(s.hwnd, WM_ACTIVATE, WPARAM(WA_INACTIVE as usize), LPARAM(0)) };
        s.update(&gfx, &theme);
        assert!(s.visible && s.blur.wait(s.born.elapsed()).is_some(), "it waits first");
        s.follow_focus(Front::Here, ms(9_000));
        for (front, at) in [(Front::Other, 0), (Front::Picker, 100), (Front::Picker, 2000), (Front::Other, 2100)] {
            s.follow_focus(front, ms(10_000 + at));
            assert!(s.visible, "{front:?} {at}");
        }
        s.follow_focus(Front::Here, ms(12_300));
        assert_eq!((s.state.text.text(), s.blur.wait(ms(12_300))), ("wea", None));
        s.follow_focus(Front::Other, ms(13_000));
        assert!(s.visible && s.blur.wait(ms(13_000)) == Some(TYPING_GRACE));
        s.follow_focus(Front::Other, ms(13_250));
        assert!(!s.visible && s.next_deadline().is_none());
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod monitor_tests {
    use super::pick_monitor;

    #[test]
    fn bar_override_wins_for_one_opening_without_dropping_default() {
        assert_eq!(pick_monitor(Some(1), Some(2)), Some(2));
        assert_eq!(pick_monitor(Some(1), None), Some(1));
        assert_eq!(pick_monitor::<u8>(None, Some(2)), Some(2));
        assert_eq!(pick_monitor::<u8>(None, None), None);
    }
}

#[cfg(test)]
mod caret_tests {
    use super::super::canvas::text_style;
    use super::*;
    use echo_ui::TextAlign;

    #[test]
    fn spotlight_view_places_caret_at_directwrite_width_including_spaces() {
        let gfx = Gfx::new().expect("gfx");
        let theme = Theme::dark();
        let paint_caret = |text: &str| {
            let mut state = State { text: TextBox::from_text(text), ..Default::default() };
            let mut session = Session::<Msg>::new();
            let mut canvas = MeasuredCanvas::new(&gfx);
            let mut caret = Rect::default();
            session.paint(&mut canvas, &theme, 1.0, &Input::default(), &[], Rect::new(0.0, 0.0, WIDTH, HEIGHT), |ui| {
                caret = view(ui, &mut state).caret_rect;
            });
            caret
        };
        let empty = paint_caret("");
        let narrow = paint_caret("iiiiiiiiii");
        let expected_narrow = gfx.measure_text("iiiiiiiiii", &text_style(&theme.font_body, TextAlign::Start)).unwrap();
        assert!((narrow.x - empty.x - expected_narrow.width).abs() < 0.01);
        let plain = paint_caret("hello");
        let spaced = paint_caret("hello ");
        assert!(spaced.x > plain.x);
    }
}
