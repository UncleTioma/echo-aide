//! The focusable window over the pill: the field, and one glass panel that shows the
//! suggestions or the answer. The compositor springs the panel; nothing ticks when idle.

use std::{path::Path, sync::Arc, time::Duration, time::Instant};

use echo_brain::http::CancelToken;
use echo_core::i18n::{tr, tr_args};
use echo_core::{
    blur_hide::{BlurHide, Front, Now, TYPING_GRACE},
    catalog::CatalogEntry,
    pill_input::{
        answer::{Answer, Status, HEADER_H},
        inline::{self, EditKey, FieldView, FocusEvent},
        layout::{self, Placement, FIELD_H, SHADOW, WIDTH},
        NavKey, Outcome, PillInput, Sources, Submit,
    },
    projects::UserAlias,
    screen_side::{Dock, Rect as PxRect},
    slash::{self, CatalogExtras, RecordAction, SlashCommand, WorkflowItem},
    spotlight::{self, Intent},
    voice,
    widgets::{TermStatus, Widget},
};
use echo_gfx::{
    windows::{
        core::{w, Result},
        Win32::{
            Foundation::HWND,
            Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_OR},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::*,
        },
    },
    Gfx, Glass, Surface, WindowTarget,
};
use echo_motion::Spring;
use echo_platform::{overlay::ImeText, uiloop, warn};
use echo_ui::{Canvas, DrawOp, Input, Key, Markdown, Rect, Session, Theme};
use windows_numerics::Vector2;

use super::{
    canvas::{replay, MeasuredCanvas, PainterCanvas},
    pill_brain::{lang_code, Job, PillWorker, Reply},
    pill_view::{self, Msg},
    spotlight::{self as textwin, WindowEvent},
    widgets::{self, Runner, TimerRequest},
};

/// Text handed to the chat window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatHandoff {
    pub prompt: String,
    pub answer: String,
}

/// Where the pill is, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub pill: PxRect,
    pub card: PxRect,
    pub area: PxRect,
    pub dock: Dock,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VoiceWindowPlan {
    inline: bool,
    need_window: bool,
    placement: Placement,
}

fn is_inline(anchor: Anchor) -> bool {
    let vertical = matches!(anchor.dock, Dock::Left | Dock::Right);
    anchor.card != anchor.pill && inline::fits(vertical, anchor.pill.width() as f32 / anchor.scale)
}

fn voice_window_plan(anchor: Anchor, has_panel: bool) -> VoiceWindowPlan {
    let inline = is_inline(anchor);
    let place = if inline { layout::place_inline } else { layout::place };
    let placement = place(anchor.pill, anchor.card, anchor.area, anchor.dock, anchor.scale);
    VoiceWindowPlan { inline, need_window: !inline || has_panel, placement }
}

/// Where one glass goes.
struct Look {
    /// Window pixels.
    rect: PxRect,
    radius: f32,
    scale: f32,
    /// Spring to `rect` (starting here if hidden) instead of jumping.
    grow_from: Option<PxRect>,
}

struct Pane {
    glass: Glass,
    surface: Option<Surface>,
    visual: Option<echo_gfx::windows::UI::Composition::SpriteVisual>,
    session: Session<Msg>,
    ops: Vec<DrawOp>,
    /// Window pixels; empty while hidden.
    rect: PxRect,
}

impl Pane {
    fn new(
        gfx: &Gfx,
        theme: &Theme,
        root: &echo_gfx::windows::UI::Composition::ContainerVisual,
        scale: f32,
    ) -> Result<Self> {
        let c = |c: echo_ui::Color| echo_gfx::Color::rgba(c.r, c.g, c.b, c.a);
        let glass = Glass::new(
            gfx,
            root,
            echo_gfx::GlassStyle {
                tint: c(theme.bar_bg).with_alpha(0.9),
                solid: c(theme.popup_solid),
                rim_top: c(theme.line),
                rim_bottom: c(theme.line),
                ..Default::default()
            },
            echo_gfx::Rect::new(0.0, 0.0, 1.0, 1.0),
            16.0 * scale,
            scale,
        )?;
        glass.visual().cast_visible(false)?;
        Ok(Pane {
            glass,
            surface: None,
            visual: None,
            session: Session::new(),
            ops: Vec::new(),
            rect: PxRect::default(),
        })
    }

    fn hide(&mut self) -> Result<()> {
        self.rect = PxRect::default();
        self.surface = None;
        self.visual = None;
        self.ops.clear();
        self.session = Session::new();
        self.glass.content().Children()?.RemoveAll()?;
        self.glass.visual().cast_visible(false)
    }

    /// Draws `ops` at the size of `rect` and moves the glass there. `spring` animates growth;
    /// content is already drawn for the final size and the glass clip reveals it.
    fn show(&mut self, gfx: &Gfx, look: Look, ops: Vec<DrawOp>) -> Result<()> {
        let Look { rect, radius, scale, grow_from } = look;
        let (w, h) = (rect.width() as f32 / scale, rect.height() as f32 / scale);
        let size = echo_gfx::metrics::surface_px(w, h, scale);
        let stale = self.surface.as_ref().is_none_or(|s| s.size_px() != size || s.is_stale(gfx));
        if stale || ops != self.ops {
            if stale {
                self.surface = Some(Surface::new(gfx, w, h, scale)?);
            }
            self.ops = ops;
            let ops = self.ops.clone();
            if let Some(surface) = &mut self.surface {
                surface.paint(gfx, move |p| {
                    p.clear();
                    let mut canvas = PainterCanvas::new(p);
                    replay(&ops, &mut canvas);
                    canvas.error.map_or(Ok(()), Err)
                })?;
                let visual = match &self.visual {
                    Some(v) => v.clone(),
                    None => {
                        let v = gfx.compositor().CreateSpriteVisual()?;
                        self.glass.content().Children()?.InsertAtTop(&v)?;
                        self.visual = Some(v.clone());
                        v
                    }
                };
                visual.SetBrush(&surface.brush(gfx)?)?;
                visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            }
        }
        let px = |r: PxRect| echo_gfx::Rect::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32);
        match grow_from {
            Some(from) => {
                if self.rect.is_empty() {
                    self.glass.put(px(from), radius * scale)?;
                }
                self.glass.animate_to(px(rect), radius * scale, Spring::CALM)?;
            }
            None => self.glass.put(px(rect), radius * scale)?,
        }
        self.rect = rect;
        self.glass.visual().cast_visible(true)
    }
}

trait Visible {
    fn cast_visible(&self, on: bool) -> Result<()>;
}

impl Visible for echo_gfx::windows::UI::Composition::ContainerVisual {
    fn cast_visible(&self, on: bool) -> Result<()> {
        use echo_gfx::windows::core::Interface;
        self.cast::<echo_gfx::windows::UI::Composition::Visual>()?.SetIsVisible(on)
    }
}

struct Window {
    hwnd: HWND,
    // Dropped before the target that hosts them.
    field: Pane,
    panel: Pane,
    _target: WindowTarget,
    /// What screen readers were last told.
    told: Option<super::uia_surfaces::PillKey>,
}

impl Window {
    fn new(gfx: &Gfx, theme: &Theme, scale: f32) -> Result<Self> {
        // SAFETY: static class and a top-level popup owned and destroyed on this thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(textwin::proc),
                hInstance: instance.into(),
                lpszClassName: w!("Echo.PillInput"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST,
                w!("Echo.PillInput"),
                w!("Echo"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let target = WindowTarget::new(gfx, hwnd, true)?;
        echo_gfx::enable_host_backdrop(hwnd)?;
        let field = Pane::new(gfx, theme, target.root(), scale)?;
        let panel = Pane::new(gfx, theme, target.root(), scale)?;
        Ok(Window { hwnd, field, panel, _target: target, told: None })
    }

    /// Only the glasses (and their shadows) catch the pointer.
    fn set_region(&self, scale: f32) {
        let pad = (SHADOW * scale / 2.0) as i32;
        // SAFETY: regions are created here; the union is handed to the system, the parts are deleted.
        unsafe {
            let union = CreateRectRgn(0, 0, 0, 0);
            for r in [self.field.rect, self.panel.rect].iter().filter(|r| !r.is_empty()) {
                let part = CreateRectRgn(r.left - pad, r.top - pad, r.right + pad, r.bottom + pad);
                CombineRgn(Some(union), Some(union), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            }
            if SetWindowRgn(self.hwnd, Some(union), true) == 0 {
                let _ = DeleteObject(union.into());
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: owned window, original UI thread.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        // Destroying posts a last deactivation; a reused handle must not receive it.
        textwin::take_events(self.hwnd);
    }
}

/// How a spoken request ended.
#[derive(Debug, PartialEq)]
pub enum VoiceReply {
    Text(String),
    Failed(String),
    /// It was an action and it has been carried out.
    Performed,
}

struct Live {
    answer: Answer,
    md: Markdown,
    widget: Option<Widget>,
    widget_scroll: f32,
    session: Option<String>,
    id: u64,
    cancel: CancelToken,
    /// Worded voice replies stream straight to the chat when `open_chat_on_reply` is on;
    /// failures and widgets unhide and show above the pill.
    hidden: bool,
}

pub struct PillWindow {
    /// Created on first use and dropped on close, so an idle bar pays nothing.
    window: Option<Window>,
    /// Who gets the keyboard back from a field window of its own.
    lease: echo_core::keyboard_lease::Lease,
    worker: PillWorker,
    runner: Runner,
    input: PillInput,
    commands: Vec<SlashCommand>,
    entries: Arc<Vec<CatalogEntry>>,
    aliases: Vec<UserAlias>,
    workflows: Vec<WorkflowItem>,
    live: Option<Live>,
    placement: Option<Placement>,
    anchor: Option<Anchor>,
    offset: f32,
    next_id: u64,
    started: Instant,
    dirty: bool,
    chat: Option<ChatHandoff>,
    chat_command: Option<String>,
    chat_session: Option<String>,
    session_updated: Option<String>,
    voice_chat_session: Option<String>,
    last_synced_session: String,
    open_settings: bool,
    record_action: Option<(RecordAction, String)>,
    settings_changed: bool,
    /// The field takes the keys; `false` when only a streaming answer, running widget or voice stays on screen.
    focused: bool,
    blur: BlurHide,
    /// The field is the pill on the bar, so this window holds only the panel.
    inline: bool,
    /// Last known pointer, window pixels: repaints and key events carry none.
    pointer: Option<echo_ui::Point>,
    /// Voice mode takes the field's place while it is on.
    voice: Option<voice::View>,
    /// `(answer id, voice turn)` of the spoken question in flight.
    voice_ask: Option<(u64, u64)>,
    voice_reply: Option<(u64, VoiceReply)>,
    /// The field's microphone was clicked.
    mic: bool,
    /// The arrows moved the selection last: a screen reader follows it.
    arrowed: bool,
    /// The window closed since [`Self::take_released`].
    released: bool,
}

impl PillWindow {
    pub fn new(dir: &Path) -> std::io::Result<Self> {
        Ok(Self {
            window: None,
            worker: PillWorker::start(dir)?,
            runner: Runner::reloading(dir),
            input: PillInput::default(),
            commands: Vec::new(),
            entries: Arc::default(),
            aliases: Vec::new(),
            workflows: Vec::new(),
            live: None,
            placement: None,
            anchor: None,
            offset: 0.0,
            next_id: 0,
            started: Instant::now(),
            dirty: false,
            chat: None,
            chat_command: None,
            chat_session: None,
            session_updated: None,
            voice_chat_session: None,
            last_synced_session: String::new(),
            open_settings: false,
            record_action: None,
            settings_changed: false,
            focused: false,
            blur: BlurHide::new(TYPING_GRACE),
            inline: false,
            lease: Default::default(),
            pointer: None,
            voice: None,
            voice_ask: None,
            voice_reply: None,
            mic: false,
            arrowed: false,
            released: false,
        })
    }

    fn has_panel(&self) -> bool {
        self.live.as_ref().is_some_and(|l| !l.hidden) || !self.input.list().is_empty()
    }

    /// Shows the voice state over the pill without taking the focus; `None` gives the field back.
    pub fn set_voice(&mut self, gfx: &Gfx, theme: &Theme, anchor: Option<Anchor>, view: Option<voice::View>) {
        let anchor_changed = self.voice.is_some() && anchor.is_some() && self.anchor != anchor;
        let panel_needed = self.has_panel() && self.window.is_none();
        if self.voice == view && !anchor_changed && !panel_needed {
            return;
        }
        self.voice = view;
        if self.voice.is_none() {
            // Saying it took a while: the answer gets its full time on screen from here.
            let now = self.started.elapsed();
            if let Some(live) = self.live.as_mut().filter(|l| !l.hidden) {
                live.answer.restart(now);
            } else if !self.focused {
                self.close();
                return;
            }
        }
        // Voice takes over from typing: a fresh window, so the focus goes back to the user's program.
        if self.voice.is_some() && self.focused {
            self.close();
        }
        if let Err(e) = self.show_voice(gfx, theme, anchor) {
            warn!("pill voice: {e}");
        }
    }

    fn show_voice(&mut self, gfx: &Gfx, theme: &Theme, anchor: Option<Anchor>) -> Result<()> {
        // Without a bar there is nowhere to show it; the reply is still spoken.
        if let Some(anchor) = anchor.filter(|_| self.voice.is_some() || (self.has_panel() && !self.focused)) {
            let plan = voice_window_plan(anchor, self.has_panel());
            self.inline = plan.inline;
            if !plan.need_window && !self.focused {
                self.anchor = Some(anchor);
                if self.window.is_some() {
                    self.close();
                }
                return Ok(());
            }
            if self.window.is_none() || self.placement != Some(plan.placement) {
                if self.window.is_none() {
                    self.window = Some(Window::new(gfx, theme, anchor.scale)?);
                }
                (self.placement, self.anchor) = (Some(plan.placement), Some(anchor));
                self.paint(gfx, theme, Input::default())?;
                let Some(hwnd) = self.window.as_ref().map(|w| w.hwnd) else { return Ok(()) };
                let r = plan.placement.window;
                // SAFETY: our own window, shown without taking the focus from the user's program.
                unsafe {
                    let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    let none = WS_EX_NOACTIVATE.0 as isize;
                    SetWindowLongPtrW(
                        hwnd,
                        GWL_EXSTYLE,
                        if self.inline || self.voice.is_none() { style | none } else { style & !none },
                    );
                    let _ =
                        SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top, r.width(), r.height(), SWP_NOACTIVATE);
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                return Ok(());
            }
        }
        self.paint(gfx, theme, Input::default())
    }

    /// Sends a spoken request the same way as a typed one; `hide_card` keeps streaming and
    /// worded answers off the pill when the chat opens instead.
    pub fn voice_ask(&mut self, turn: u64, text: String, hide_card: bool) {
        if let Some(live) = self.live.take() {
            live.cancel.cancel();
        }
        self.voice_chat_session = None;
        self.offset = 0.0;
        self.dirty = true;
        self.next_id += 1;
        let cancel = CancelToken::new();
        let live = Live {
            answer: Answer::new(text.clone()),
            md: Markdown::parse(""),
            widget: None,
            widget_scroll: 0.0,
            session: None,
            id: self.next_id,
            cancel,
            hidden: hide_card,
        };
        self.voice_ask = Some((live.id, turn));
        let job = Job::Ask { id: live.id, text, voice: true, cancel: live.cancel.clone() };
        self.live = Some(live);
        if self.worker.tx.send(job).is_err() {
            if let Some(live) = &mut self.live {
                live.hidden = false;
                live.answer.fail(String::new(), self.started.elapsed());
            }
            self.voice_reply = Some((turn, VoiceReply::Failed(String::new())));
        }
    }

    /// Cancels the spoken question and hides its answer; a text field in use stays.
    pub fn dismiss_voice(&mut self) {
        self.voice_ask = None;
        self.voice_reply = None;
        if self.focused {
            return;
        }
        if let Some(live) = self.live.take() {
            live.cancel.cancel();
        }
        self.dirty = true;
        if self.voice.is_none() {
            self.close();
        }
    }

    pub fn take_voice_reply(&mut self) -> Option<(u64, VoiceReply)> {
        self.voice_reply.take()
    }

    fn answered(&mut self, id: u64, reply: VoiceReply) {
        if let Some((_, turn)) = self.voice_ask.take_if(|(asked, _)| *asked == id) {
            self.voice_reply = Some((turn, reply));
        }
    }

    pub fn take_voice_toggle(&mut self) -> bool {
        std::mem::take(&mut self.mic)
    }

    pub fn take_chat_handoff(&mut self) -> Option<ChatHandoff> {
        self.chat.take()
    }

    pub fn take_chat_command(&mut self) -> Option<String> {
        self.chat_command.take()
    }

    pub fn take_chat_session(&mut self) -> Option<String> {
        self.chat_session.take()
    }

    pub fn take_session_updated(&mut self) -> Option<String> {
        self.session_updated.take()
    }

    pub fn take_voice_chat_session(&mut self) -> Option<String> {
        self.voice_chat_session.take()
    }

    pub fn sync_session(&mut self, id: &str) {
        if !id.is_empty() && self.last_synced_session != id {
            self.last_synced_session = id.to_owned();
            let _ = self.worker.tx.send(Job::SyncSession(id.to_owned()));
        }
    }

    pub fn take_open_settings(&mut self) -> bool {
        std::mem::take(&mut self.open_settings)
    }

    pub fn take_record(&mut self) -> Option<(RecordAction, String)> {
        self.record_action.take()
    }

    /// The text field has the keyboard.
    pub fn input_open(&self) -> bool {
        self.focused
    }

    /// Voice mode is currently shown by or on the pill.
    pub fn in_voice(&self) -> bool {
        self.voice.is_some()
    }

    /// The window of the field when that is not the bar itself.
    pub fn field_id(&self) -> Option<isize> {
        self.hwnd_id().filter(|_| self.focused && !self.inline)
    }

    /// The pill's own topmost window, while there is one.
    pub fn hwnd_id(&self) -> Option<isize> {
        self.window.as_ref().map(|w| w.hwnd.0 as isize)
    }

    pub fn obstacles_px(&self) -> Vec<PxRect> {
        let (Some(w), Some(p)) = (&self.window, &self.placement) else {
            return Vec::new();
        };
        [w.field.rect, w.panel.rect]
            .into_iter()
            .filter(|r| !r.is_empty())
            .map(|r| {
                PxRect::new(
                    p.window.left + r.left,
                    p.window.top + r.top,
                    p.window.left + r.right,
                    p.window.top + r.bottom,
                )
            })
            .collect()
    }

    /// True once after the window closed and freed its pictures; not when it opened again at once.
    pub fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released) && self.window.is_none()
    }

    pub fn take_settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_changed)
    }

    /// Alt+Space: takes the field, or closes everything.
    pub fn toggle(&mut self, gfx: &Gfx, theme: &Theme, anchor: Anchor) {
        match inline::focus(self.focused, FocusEvent::Hotkey) {
            inline::Change::Release => self.close(),
            _ => self.take_focus(gfx, theme, anchor),
        }
    }

    /// A click on the pill: takes the field if needed and puts the caret under the pointer,
    /// `x` DIPs from where the text starts.
    pub fn click(&mut self, gfx: &Gfx, theme: &Theme, anchor: Anchor, x: f32) {
        if self.voice.is_some() {
            return;
        }
        if inline::focus(self.focused, FocusEvent::Click) == inline::Change::Take {
            self.take_focus(gfx, theme, anchor);
        }
        if !self.keyboard_wanted() || self.input.text.composition_cursor().is_some() {
            return;
        }
        let text = self.input.text.text();
        let mut canvas = MeasuredCanvas::new(gfx);
        let at = inline::caret_at(text.chars().count(), x, |i| {
            let end = echo_core::textbox::char_to_byte(text, i);
            canvas.measure_text(&text[..end], &echo_ui::TextStyle::new(12.0, 400)).x
        });
        self.input.text.set_selection(at, at);
    }

    /// A click elsewhere on the bar, or the keyboard going to another window.
    pub fn leave(&mut self, event: FocusEvent) {
        if inline::focus(self.focused && self.inline, event) == inline::Change::Release {
            self.release();
        }
    }

    /// Windows took the keyboard away; `follow_focus` decides whether the field lets go.
    pub fn blurred(&mut self) {
        self.blur.left();
    }

    /// Closes the field once another program has the focus for good. Win+Space and back is not
    /// that: the text, the caret and the keyboard stay.
    pub fn follow_focus(&mut self, front: Front, held: bool, at: Duration) {
        let now = Now { allowed: self.focused, front, minimized: false, held };
        if self.blur.step(now, at) {
            self.release();
        }
    }

    /// When to look at the focus again.
    pub fn blur_wait(&self, at: Duration) -> Option<Duration> {
        self.blur.wait(at).filter(|_| self.focused)
    }

    /// The field lets go; closes the card too unless voice, a streaming answer or a running widget keeps it.
    fn release(&mut self) {
        let keep = self.voice.is_some()
            || self.live.as_ref().is_some_and(|live| match &live.widget {
                Some(widget) => widget.runs_here(),
                None => !live.hidden && live.answer.status() == Status::Streaming,
            });
        if keep {
            self.focused = false;
            self.input.close();
            self.dirty = true;
        } else {
            self.close();
        }
    }

    #[cfg(test)]
    pub(crate) fn show_test_answer(
        &mut self,
        gfx: &Gfx,
        theme: &Theme,
        prompt: &str,
        text: Option<&str>,
        widget: Option<Widget>,
    ) {
        self.next_id += 1;
        let mut answer = Answer::new(prompt);
        if let Some(text) = text {
            answer.finish(text.to_string(), self.started.elapsed());
        } else if let Some(widget) = &widget {
            answer.finish(widget.summary(widgets::now_ms()), self.started.elapsed());
        }
        let md = Markdown::parse(answer.text());
        self.live = Some(Live {
            answer,
            md,
            widget,
            widget_scroll: 0.0,
            session: None,
            id: self.next_id,
            cancel: CancelToken::new(),
            hidden: false,
        });
        if !self.input.list().is_empty() {
            let _ = self.input.key(NavKey::Escape);
        }
        let _ = self.paint(gfx, theme, Input::default());
    }

    #[cfg(test)]
    pub(super) fn test_live_id(&self) -> Option<u64> {
        self.live.as_ref().map(|l| l.id)
    }

    #[cfg(test)]
    pub(super) fn handle_test_reply(&mut self, reply: Reply) {
        let now = self.started.elapsed();
        self.handle_reply(reply, now);
    }

    #[cfg(test)]
    pub(super) fn has_test_panel(&self) -> bool {
        self.window.as_ref().is_some_and(|w| !w.panel.rect.is_empty())
    }

    /// The bar holds the keyboard while this is true.
    pub fn keyboard_wanted(&self) -> bool {
        self.focused && self.inline
    }

    pub fn field_view(&self) -> FieldView {
        let busy = self.live.as_ref().is_some_and(|l| !l.hidden && l.answer.status() == Status::Streaming);
        FieldView::of(&self.input.text, self.keyboard_wanted(), busy)
    }

    /// A key the bar received for the pill.
    pub fn key(&mut self, vk: u16, shift: bool, ctrl: bool) {
        let Some(key) = super::host::map_key(vk) else { return };
        if self.input.text.composition_cursor().is_some() {
            return;
        }
        let nav = match key {
            Key::Escape => Some(NavKey::Escape),
            Key::Enter if !shift => Some(NavKey::Enter),
            Key::Tab => Some(NavKey::Tab),
            Key::Up => Some(NavKey::Up),
            Key::Down => Some(NavKey::Down),
            _ => None,
        };
        if let Some(nav) = nav {
            self.navigate(nav);
            return;
        }
        let edit = match key {
            Key::Left => EditKey::Left,
            Key::Right => EditKey::Right,
            Key::Home => EditKey::Home,
            Key::End => EditKey::End,
            Key::Backspace => EditKey::Backspace,
            Key::Delete => EditKey::Delete,
            Key::Char(c) if ctrl => EditKey::Ctrl(c),
            _ => return,
        };
        let paste = (ctrl && key == Key::Char('V'))
            .then(|| echo_platform::screen::get_clipboard_text().ok().flatten())
            .flatten();
        let out = inline::edit(&mut self.input.text, edit, shift, ctrl, paste.as_deref());
        if let Some(text) = out.copy {
            copy(&text);
        }
        if out.changed {
            self.edited();
        }
        self.dirty = true;
    }

    pub fn typed(&mut self, ch: char) {
        let mut buf = [0u8; 4];
        self.input.text.insert(ch.encode_utf8(&mut buf));
        self.edited();
    }

    pub fn ime(&mut self, step: ImeText) {
        match step {
            ImeText::Update { text, cursor } => {
                let cursor = echo_core::textbox::utf16_to_char(&text, cursor);
                self.input.text.set_composition(&text, cursor);
            }
            ImeText::Commit(text) => {
                self.input.text.commit_composition(&text);
                self.edited();
            }
            ImeText::Cancel => drop(self.input.text.cancel_composition()),
        }
        self.dirty = true;
    }

    fn edited(&mut self) {
        self.drop_finished_answer();
        self.refresh();
    }

    fn navigate(&mut self, key: NavKey) {
        // Esc on an answer dismisses everything once the list is gone.
        let outcome = self.input.key(key);
        self.apply(outcome);
        self.arrowed = matches!(key, NavKey::Up | NavKey::Down);
        if let Some(p) = &self.placement {
            let height = p.max_panel as f32 / self.anchor.map_or(1.0, |a| a.scale);
            self.offset = pill_view::reveal(self.offset, self.input.selected(), height);
        }
    }

    fn take_focus(&mut self, gfx: &Gfx, theme: &Theme, anchor: Anchor) {
        if let Err(e) = self.open(gfx, theme, anchor) {
            warn!("pill input: {e}");
            self.close();
        }
    }

    fn open(&mut self, gfx: &Gfx, theme: &Theme, anchor: Anchor) -> Result<()> {
        if self.window.is_none() {
            self.window = Some(Window::new(gfx, theme, anchor.scale)?);
        }
        self.inline = is_inline(anchor);
        let place = if self.inline { layout::place_inline } else { layout::place };
        let placement = place(anchor.pill, anchor.card, anchor.area, anchor.dock, anchor.scale);
        self.placement = Some(placement);
        self.anchor = Some(anchor);
        self.input.open();
        self.focused = true;
        self.blur = BlurHide::new(TYPING_GRACE);
        let _ = self.worker.tx.send(Job::Load);
        self.rebuild_commands();
        self.reload();
        let Some(window) = &self.window else { return Ok(()) };
        let (hwnd, r) = (window.hwnd, placement.window);
        // SAFETY: our own window; activation follows a click or a hotkey of this process.
        unsafe {
            // Under an inline field a click on the panel must not take the bar's keyboard.
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let none = WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, if self.inline { style | none } else { style & !none });
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top, r.width(), r.height(), SWP_NOACTIVATE);
        }
        self.paint(gfx, theme, Input::default())?;
        let test = std::env::var_os("ECHO_TEST").is_some() || self.inline;
        // SAFETY: as above; ECHO_TEST and an inline field keep the focus where it is.
        unsafe {
            if !test && !self.lease.held() {
                let front = GetForegroundWindow();
                self.lease.take(front.0 as isize, front == hwnd);
            }
            let _ = ShowWindow(hwnd, if test { SW_SHOWNOACTIVATE } else { SW_SHOW });
            if !test {
                echo_platform::focus::take(hwnd);
            }
        }
        Ok(())
    }

    /// Spotlight's "Ask Echo": opens the field and answers `prompt` in the panel.
    pub fn ask(&mut self, gfx: &Gfx, theme: &Theme, anchor: Anchor, prompt: String) {
        if let Err(e) = self.open(gfx, theme, anchor) {
            warn!("pill input: {e}");
            self.close();
            return;
        }
        self.submit(Submit { query: prompt.clone(), intent: Intent::Ask(prompt) });
    }

    /// The pill has a window of its own open: a field, an answer or voice mode.
    pub fn covers_pill(&self) -> bool {
        self.window.is_some()
    }

    /// That window lies over the pill. An inline field's panel is beside the bar.
    pub fn hides_pill(&self) -> bool {
        self.window.is_some() && !self.inline
    }

    /// Hides everything and frees the surfaces; the unsent draft stays.
    pub fn close(&mut self) {
        if let Some(live) = self.live.take() {
            live.cancel.cancel();
        }
        self.input.close();
        self.focused = false;
        self.offset = 0.0;
        self.pointer = None;
        self.give_keyboard_back();
        self.released |= self.window.take().is_some();
    }

    /// The separate field window (vertical dock) took the focus: destroying it while in front
    /// would let Windows pick any window.
    fn give_keyboard_back(&mut self) {
        let Some(window) = &self.window else { return };
        // SAFETY: no arguments.
        let in_front = unsafe { GetForegroundWindow() } == window.hwnd;
        if let Some(owner) = self.lease.release(in_front) {
            echo_platform::focus::give_back(owner);
        }
    }

    fn sources<'a>(commands: &'a [SlashCommand], entries: &'a [CatalogEntry], aliases: &'a [UserAlias]) -> Sources<'a> {
        Sources { commands, entries, aliases, lang: lang_code() }
    }

    fn rebuild_commands(&mut self) {
        let projects = spotlight::projects(&self.entries);
        let mut workflows: Vec<_> =
            self.aliases.iter().map(|a| WorkflowItem { alias: a.alias.clone(), name: a.name.clone() }).collect();
        for wf in &self.workflows {
            if !workflows.iter().any(|existing| existing.alias.eq_ignore_ascii_case(&wf.alias)) {
                workflows.push(wf.clone());
            }
        }
        self.commands = slash::full_catalog(
            Some(slash::builtin_commands()),
            CatalogExtras { projects: &projects, workflows: &workflows },
        );
    }

    pub fn refresh_language(&mut self) {
        self.rebuild_commands();
        self.refresh();
    }

    fn reload(&mut self) {
        let sources = Self::sources(&self.commands, &self.entries, &self.aliases);
        self.input.reload(&sources);
        self.dirty = true;
    }

    fn refresh(&mut self) {
        self.arrowed = false;
        let sources = Self::sources(&self.commands, &self.entries, &self.aliases);
        self.input.refresh(&sources);
        self.offset = 0.0;
        self.dirty = true;
    }

    /// A finished answer makes way for the suggestions as soon as the user types again.
    fn drop_finished_answer(&mut self) {
        if self.live.as_ref().is_some_and(|l| !l.hidden && l.answer.status() != Status::Streaming) {
            self.live = None;
        }
    }

    fn submit(&mut self, submit: Submit) {
        if let Some(live) = self.live.take() {
            live.cancel.cancel();
        }
        self.offset = 0.0;
        self.dirty = true;
        // Some resolver rows (web, sites) carry no slash line: send what was typed.
        let intent = match submit.intent {
            Intent::Slash(line) if line.is_empty() => Intent::Ask(submit.query.clone()),
            Intent::Alias(alias) if !self.aliases.iter().any(|a| a.alias.eq_ignore_ascii_case(&alias)) => {
                Intent::Slash(format!("/{alias}"))
            }
            other => other,
        };
        match intent {
            // Text answers (calc, questions, commands) go through the brain.
            Intent::Ask(text) | Intent::Slash(text) => {
                self.next_id += 1;
                let cancel = CancelToken::new();
                let live = Live {
                    answer: Answer::new(submit.query),
                    md: Markdown::parse(""),
                    widget: None,
                    widget_scroll: 0.0,
                    session: None,
                    id: self.next_id,
                    cancel,
                    hidden: false,
                };
                let _ = self.worker.tx.send(Job::Ask { id: live.id, text, voice: false, cancel: live.cancel.clone() });
                self.live = Some(live);
            }
            intent => {
                let _ = self.worker.tx.send(Job::Run(intent));
                self.close();
            }
        }
    }

    fn apply(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Ignored => {}
            Outcome::Handled => self.dirty = true,
            Outcome::Edited => self.refresh(),
            Outcome::Close => self.close(),
            Outcome::Submit(submit) => self.submit(submit),
        }
    }

    fn receive(&mut self) {
        let now = self.started.elapsed();
        while let Ok(reply) = self.worker.rx.try_recv() {
            self.handle_reply(reply, now);
        }
    }

    fn handle_reply(&mut self, reply: Reply, now: Duration) {
        let current = |live: &Option<Live>, id| live.as_ref().is_some_and(|l| l.id == id);
        match reply {
            Reply::Sources { entries, aliases, workflows } => {
                self.entries = entries;
                self.aliases = aliases;
                self.workflows = workflows;
                self.rebuild_commands();
                self.reload();
            }
            Reply::Delta { id, text } if current(&self.live, id) => {
                if let Some(live) = &mut self.live {
                    live.answer.push(&text);
                    live.md.append(&text);
                    self.dirty |= !live.hidden;
                }
            }
            Reply::Restart { id } if current(&self.live, id) => {
                if let Some(live) = &mut self.live {
                    live.answer.clear_streamed();
                    live.md = Markdown::parse("");
                    self.dirty |= !live.hidden;
                }
            }
            Reply::Switched { id, name } if current(&self.live, id) => {
                if let Some(live) = &mut self.live {
                    live.answer.switch(&format!("*↪ {} {name}*", tr("switched to")));
                    live.md = Markdown::parse(live.answer.text());
                    self.dirty |= !live.hidden;
                }
            }
            Reply::Notice { id, text } if current(&self.live, id) => {
                if let Some(live) = &mut self.live {
                    live.answer.notice = text;
                    self.dirty |= !live.hidden;
                }
            }
            Reply::Done { id, text, session } if current(&self.live, id) => {
                if self.voice_ask.as_ref().is_some_and(|(asked, _)| *asked == id) {
                    self.voice_chat_session = session.clone();
                }
                self.answered(id, VoiceReply::Text(text.clone()));
                if let Some(session_id) = &session {
                    self.last_synced_session = session_id.clone();
                    self.session_updated = Some(session_id.clone());
                }
                if self.live.as_ref().is_some_and(|l| l.hidden) {
                    // Worded voice replies go straight to the chat, so drop the hidden card state.
                    self.live = None;
                    self.dirty = true;
                } else if let Some(live) = &mut self.live {
                    live.session = session;
                    live.answer.finish(text, now);
                    live.md = Markdown::parse(live.answer.text());
                    self.dirty = true;
                }
            }
            Reply::Saved { id, session } => {
                self.last_synced_session = session.clone();
                self.session_updated = Some(session.clone());
                if let Some(live) = self.live.as_mut().filter(|l| l.id == id) {
                    live.session = Some(session);
                }
            }
            Reply::Failed { id, message } if current(&self.live, id) => {
                self.answered(id, VoiceReply::Failed(message.clone()));
                if let Some(live) = &mut self.live {
                    live.hidden = false;
                    live.answer.fail(message, now);
                    live.md = Markdown::parse(live.answer.text());
                    self.dirty = true;
                }
            }
            Reply::WidgetReady { id, widget, effect, settings_changed } if current(&self.live, id) => {
                let ms = widgets::now_ms();
                let summary = widget.summary(ms);
                self.answered(id, widget_reply(&widget));
                if settings_changed {
                    self.settings_changed = true;
                }
                if let Some(effect) = effect {
                    self.runner.perform(&id.to_string(), effect);
                }
                if let Some(live) = &mut self.live {
                    live.hidden = false;
                    live.answer.finish(summary, now);
                    live.widget = Some(*widget);
                    live.widget_scroll = 0.0;
                    self.dirty = true;
                }
            }
            Reply::OpenSettings { id } if current(&self.live, id) => {
                self.answered(id, VoiceReply::Performed);
                self.open_settings = true;
                self.close();
            }
            Reply::Record { id, action, arg } if current(&self.live, id) => {
                self.answered(id, VoiceReply::Performed);
                self.record_action = Some((action, arg));
                self.close();
            }
            Reply::ChatCommand { id, line } if current(&self.live, id) => {
                self.answered(id, VoiceReply::Performed);
                self.chat_command = Some(line);
                self.close();
            }
            Reply::Performed { id } if current(&self.live, id) => {
                self.answered(id, VoiceReply::Performed);
                self.close();
            }
            _ => {}
        }
    }

    pub fn take_timer_requests(&mut self) -> Vec<TimerRequest> {
        std::mem::take(&mut self.runner.timers)
    }

    fn widget_updates(&mut self) {
        for (id, update) in self.runner.poll() {
            let Some(live) = self.live.as_mut().filter(|l| l.id.to_string() == id) else { continue };
            let Some(widget) = &mut live.widget else { continue };
            widget.apply(update);
            self.dirty = true;
            if !widget.is_pending() {
                // The countdown to collapse starts when there is something to read.
                live.answer.finish(widget.summary(widgets::now_ms()), self.started.elapsed());
            }
        }
    }

    /// A widget that is loading or counting keeps the answer open.
    fn busy_widget(&self) -> Option<&Widget> {
        let widget = self.live.as_ref()?.widget.as_ref()?;
        (widget.is_pending() || widget.tick_every(widgets::now_ms()).is_some()).then_some(widget)
    }

    /// Time left until the answer collapses; `None` when nothing is counting down.
    pub fn next_deadline(&self) -> Option<Duration> {
        if self.voice.is_some() {
            return None;
        }
        if let Some(widget) = self.busy_widget() {
            return widget.tick_every(widgets::now_ms()).filter(|_| self.window.is_some());
        }
        let at = self.live.as_ref().filter(|l| !l.hidden)?.answer.collapse_at()?;
        Some(at.saturating_sub(self.started.elapsed()))
    }

    pub fn update(&mut self, gfx: &Gfx, theme: &Theme) {
        self.receive();
        self.widget_updates();
        let now = self.started.elapsed();
        let busy = self.busy_widget().is_some();
        // Each wake of a counting widget repaints it.
        self.dirty |= self.busy_widget().is_some_and(|w| w.tick_every(widgets::now_ms()).is_some());
        // Voice mode keeps the answer until it has finished saying it.
        if !busy && self.voice.is_none() && self.live.as_ref().is_some_and(|l| !l.hidden && l.answer.expired(now)) {
            if self.focused {
                self.live = None;
                self.dirty = true;
            } else {
                self.close();
            }
        }
        let Some(hwnd) = self.window.as_ref().map(|w| w.hwnd) else { return };
        for event in textwin::take_events(hwnd) {
            match event {
                WindowEvent::Blur if self.focused => self.blurred(),
                // The window closed or lost focus: drop the field and whatever does not need to stay.
                WindowEvent::Close | WindowEvent::Blur => self.release(),
                WindowEvent::Menu(_) | WindowEvent::Select(_) => {}
                WindowEvent::Leave => {
                    self.pointer = None;
                    self.dirty = true;
                }
                WindowEvent::Input(input) => {
                    self.pointer = input.pointer.or(self.pointer);
                    self.input_event(gfx, theme, input);
                }
            }
            if self.window.is_none() {
                return;
            }
        }
        let stale = self.window.as_ref().is_some_and(|w| w.field.surface.as_ref().is_some_and(|s| s.is_stale(gfx)));
        if self.dirty || stale {
            if let Err(e) = self.paint(gfx, theme, Input::default()) {
                warn!("pill input paint: {e}");
            }
        }
    }

    fn input_event(&mut self, gfx: &Gfx, theme: &Theme, input: Input) {
        if let Some(k) = input.keys.first().filter(|_| self.input.text.composition_cursor().is_none()) {
            let key = match k.key {
                Key::Escape => Some(NavKey::Escape),
                Key::Enter => Some(NavKey::Enter),
                Key::Tab => Some(NavKey::Tab),
                Key::Up => Some(NavKey::Up),
                Key::Down => Some(NavKey::Down),
                _ => None,
            };
            if let Some(key) = key {
                self.navigate(key);
                return;
            }
        }
        if let Err(e) = self.paint(gfx, theme, input) {
            warn!("pill input: {e}");
        }
    }

    /// Runs both views, handles their clicks and puts the pictures on the glasses.
    fn paint(&mut self, gfx: &Gfx, theme: &Theme, input: Input) -> Result<()> {
        self.dirty = false;
        let (Some(placement), Some(anchor)) = (self.placement, self.anchor) else { return Ok(()) };
        let scale = anchor.scale;
        let Some(window) = &mut self.window else { return Ok(()) };
        let pointer = self.pointer;
        let local = |rect: PxRect| {
            let mut input = input.clone();
            input.pointer = input.pointer.or(pointer);
            input.pointer = input
                .pointer
                .map(|p| echo_ui::Point::new((p.x - rect.left as f32) / scale, (p.y - rect.top as f32) / scale));
            input
        };
        let mut actions = Vec::new();

        // The field window: voice mode (when not inline), or typing beside a bar too narrow for it.
        let show_field = (self.voice.is_some() || self.focused) && !self.inline;
        let field_input = local(placement.field);
        let events = window.field.session.step(&field_input);
        actions.extend(clicks(&events));
        let before = self.input.text.text().to_owned();
        let mut canvas = MeasuredCanvas::new(gfx);
        let busy = self.live.as_ref().is_some_and(|l| !l.hidden && l.answer.status() == Status::Streaming);
        let mut copied = None;
        let pill = &mut self.input;
        let voice = self.voice.as_ref();
        let field_theme = pill_view::field_theme(theme);
        if show_field {
            window.field.session.paint(
                &mut canvas,
                &field_theme,
                scale,
                &field_input,
                &events,
                Rect::new(0.0, 0.0, WIDTH, FIELD_H),
                |ui| match voice {
                    Some(view) => pill_view::voice(ui, view),
                    None => copied = pill_view::field(ui, pill, busy).copied,
                },
            );
        }
        if show_field {
            let look = Look { rect: placement.field, radius: FIELD_H / 2.0, scale, grow_from: None };
            window.field.show(gfx, look, canvas.rec.ops)?;
        } else {
            window.field.hide()?;
        }

        if before != self.input.text.text() {
            self.drop_finished_answer();
            self.refresh();
            self.dirty = true;
        }
        let Some(window) = &mut self.window else { return Ok(()) };

        // The panel: an answer wins until the user asks for something else.
        let items = self.input.list();
        let max_h = placement.max_panel as f32 / scale;
        let mut panel_input = local(window.panel.rect);
        // Typing belongs to the field: a focused panel button must not react to it.
        panel_input.keys.clear();
        panel_input.text.clear();
        panel_input.ime.clear();
        panel_input.paste = None;
        let over_panel = pointer.is_some_and(|p| window.panel.rect.contains(p.x as i32, p.y as i32));
        if !over_panel {
            panel_input.pointer = None;
        }
        let events = window.panel.session.step(&panel_input);
        actions.extend(clicks(&events));
        let mut canvas = MeasuredCanvas::new(gfx);
        let mut height = 0.0;
        let show_answer = self.live.as_ref().is_some_and(|l| !l.hidden) && items.is_empty();
        if let Some(live) = self.live.as_mut().filter(|_| show_answer) {
            let now = self.started.elapsed();
            let shown = live.widget.as_ref().map(|w| w.card(widgets::now_ms()));
            if panel_input.wheel.y != 0.0 {
                if let Some(card) = &shown {
                    let overflow = (super::widgets::view::height(card) + HEADER_H + 16.0 - max_h).max(0.0);
                    live.widget_scroll =
                        (live.widget_scroll - panel_input.wheel.y * pill_view::ROW_H).clamp(0.0, overflow);
                } else {
                    live.answer.wheel(panel_input.wheel.y * pill_view::ROW_H);
                }
            }
            live.answer.hover(over_panel, now);
            let scroll = live.widget_scroll;
            window.panel.session.paint(
                &mut canvas,
                theme,
                scale,
                &panel_input,
                &events,
                Rect::new(0.0, 0.0, WIDTH, max_h),
                |ui| {
                    height = match &shown {
                        Some(shown) => pill_view::widget_scrolled(ui, &live.answer.prompt, shown, scroll, max_h, theme),
                        None => pill_view::answer(ui, &mut live.answer, &mut live.md, theme),
                    }
                    .min(max_h);
                },
            );
        } else if !items.is_empty() {
            height = pill_view::list_height(items.len()).min(max_h);
            self.offset = (self.offset - panel_input.wheel.y * pill_view::ROW_H)
                .clamp(0.0, (pill_view::list_height(items.len()) - height).max(0.0));
            let (selected, offset) = (self.input.selected(), self.offset);
            window.panel.session.paint(
                &mut canvas,
                theme,
                scale,
                &panel_input,
                &events,
                Rect::new(0.0, 0.0, WIDTH, max_h),
                |ui| pill_view::list(ui, items, selected, offset, height),
            );
        }
        if height > 0.0 {
            let rect = placement.panel((height * scale).round() as i32);
            // Only growth is animated; a shrinking list snaps, so the window region never cuts it.
            let grows = rect.height() >= window.panel.rect.height();
            let grow_from = grows.then(|| placement.panel(0));
            window.panel.show(gfx, Look { rect, radius: 16.0, scale, grow_from }, canvas.rec.ops)?;
        } else {
            window.panel.hide()?;
        }
        window.set_region(scale);
        let field = show_field.then(|| {
            let at = echo_ui::Point::new(placement.field.left as f32 / scale, placement.field.top as f32 / scale);
            (&window.field.session, at)
        });
        let rect = window.panel.rect;
        let panel = (!rect.is_empty()).then(|| {
            let at = echo_ui::Point::new(rect.left as f32 / scale, rect.top as f32 / scale);
            (&window.panel.session, at)
        });
        let shown = super::uia_surfaces::PillShown {
            voice: self.voice.as_ref(),
            answer: self
                .live
                .as_ref()
                .filter(|_| show_answer)
                .map(|l| (l.answer.prompt.as_str(), l.answer.text(), l.answer.status() == Status::Streaming)),
            items: self.input.list(),
            selected: self.input.selected(),
            arrowed: self.arrowed,
        };
        let size = (placement.window.width() as f32 / scale, placement.window.height() as f32 / scale);
        // Tokens and the voice level repaint often: build only when what is read changed.
        let key = super::uia_surfaces::PillKey::new(field, panel, &shown, size);
        if window.told.as_ref() != Some(&key) {
            window.told = Some(key);
            let tree = super::uia_surfaces::pill_tree(field, panel, &shown, size);
            let how = super::uia::Behaviour { focus_fields: true, ..Default::default() };
            super::uia::publish_tree(window.hwnd, tree, scale, how);
        }

        for action in actions {
            match action {
                Msg::Aliases => {
                    self.drop_finished_answer();
                    let sources = Self::sources(&self.commands, &self.entries, &self.aliases);
                    self.input.toggle_aliases(&sources);
                    self.offset = 0.0;
                    self.dirty = true;
                }
                Msg::Voice => {
                    self.mic = true;
                    uiloop::post(uiloop::Event::WorkerReady);
                }
                Msg::Pick(i) => {
                    let outcome = self.input.pick(i);
                    self.apply(outcome);
                }
                Msg::Widget(echo_core::widgets::Cmd::OpenTab(tab)) => {
                    let line = self.live.as_ref().and_then(|l| l.widget.as_ref()).map(|w| w.tab_command(&tab));
                    if let Some(line) = line {
                        self.chat_command = Some(line);
                        self.close();
                    }
                }
                Msg::Widget(cmd) => {
                    if let Some(live) = &mut self.live {
                        if let Some(widget) = &mut live.widget {
                            if let Some(effect) = widget.press(&cmd, widgets::now_ms()) {
                                self.runner.perform(&live.id.to_string(), effect);
                            }
                            if !widget.is_pending() {
                                live.answer.finish(widget.summary(widgets::now_ms()), self.started.elapsed());
                            }
                            self.dirty = true;
                        }
                    }
                }
                Msg::Copy => {
                    if let Some(live) = &self.live {
                        let secret = live.widget.as_ref().is_some_and(|w| w.secret().is_some());
                        copy_text(live.answer.text(), secret);
                    }
                }
                Msg::OpenInChat => {
                    if let Some(live) = &self.live {
                        if let Some(session) = live.session.clone() {
                            self.chat_session = Some(session);
                        } else {
                            self.chat = Some(ChatHandoff {
                                prompt: live.answer.prompt.clone(),
                                answer: live.answer.text().to_string(),
                            });
                        }
                        self.close();
                        // Let the app pick the hand-off up.
                        uiloop::post(uiloop::Event::WorkerReady);
                    }
                }
            }
        }
        if let Some(text) = copied {
            copy(&text);
        }
        if !show_field && height == 0.0 && !self.focused {
            self.close();
        }
        Ok(())
    }
}

/// What voice says about a widget answer: a command still waiting for its Run button
/// has not been done.
fn widget_reply(widget: &Widget) -> VoiceReply {
    match widget {
        Widget::LaunchConfirmation { address, .. } => {
            VoiceReply::Failed(tr_args("Confirmation required: {input}", &[("input", address)]))
        }
        Widget::Terminal { status: TermStatus::Ready, command, .. } => {
            VoiceReply::Failed(tr_args("Confirmation required: {input}", &[("input", command)]))
        }
        _ => VoiceReply::Performed,
    }
}

fn clicks(events: &[echo_ui::Event<Msg>]) -> impl Iterator<Item = Msg> + '_ {
    events.iter().filter_map(|e| match e {
        echo_ui::Event::Click { action, button: echo_ui::Button::Left, .. } => action.clone(),
        _ => None,
    })
}

fn copy(text: &str) {
    copy_text(text, false);
}

fn copy_text(text: &str, secret: bool) {
    if std::env::var_os("ECHO_TEST").is_none() {
        if let Err(e) = super::clip::copy_text(text, secret) {
            warn!("pill copy: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_confirmation_is_announced_as_pending() {
        let widget = Widget::LaunchConfirmation {
            address: "https://example.com".into(),
            launch: Some(("https://example.com".into(), String::new())),
        };
        assert!(matches!(widget_reply(&widget), VoiceReply::Failed(text) if text.contains("example.com")));
    }

    const AREA: PxRect = PxRect::new(0, 0, 1920, 1080);

    fn bar_anchor(dock: Dock, pill_w: i32) -> Anchor {
        let card = match dock {
            Dock::Bottom => PxRect::new(0, 1016, 1920, 1080),
            Dock::Top => PxRect::new(0, 0, 1920, 64),
            Dock::Left => PxRect::new(0, 0, 64, 1080),
            Dock::Right => PxRect::new(1856, 0, 1920, 1080),
        };
        let pill = match dock {
            Dock::Bottom | Dock::Top => PxRect::new(200, card.top + 10, 200 + pill_w, card.top + 54),
            Dock::Left | Dock::Right => PxRect::new(card.left + 8, 200, card.left + 56, 236),
        };
        Anchor { pill, card, area: AREA, dock, scale: 1.0 }
    }

    #[test]
    fn inline_voice_uses_no_field_window_while_vertical_narrow_and_floating_do() {
        for dock in [Dock::Bottom, Dock::Top] {
            let anchor = bar_anchor(dock, 236);
            let idle = voice_window_plan(anchor, false);
            assert!(idle.inline && !idle.need_window);
            assert_eq!(idle.placement, layout::place_inline(anchor.pill, anchor.card, AREA, dock, 1.0));

            let answered = voice_window_plan(anchor, true);
            assert!(answered.inline && answered.need_window);
            assert_eq!(answered.placement, idle.placement);
        }

        for anchor in [
            bar_anchor(Dock::Left, 48),
            bar_anchor(Dock::Right, 48),
            bar_anchor(Dock::Bottom, 44),
            Anchor {
                pill: PxRect::new(830, 1032, 1090, 1068),
                card: PxRect::new(830, 1032, 1090, 1068),
                area: AREA,
                dock: Dock::Bottom,
                scale: 1.0,
            },
        ] {
            let plan = voice_window_plan(anchor, false);
            assert!(!plan.inline && plan.need_window, "{anchor:?}");
            assert_eq!(plan.placement, layout::place(anchor.pill, anchor.card, AREA, anchor.dock, 1.0));
        }
    }

    #[test]
    fn inline_voice_lifecycle_hides_no_pill_and_keeps_click_off_field() {
        if std::env::var_os("ECHO_TEST").is_none() {
            return;
        }
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDir(std::env::temp_dir().join(format!("echo-pill-voice-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let gfx = Gfx::new().expect("gfx");
        let theme = Theme::dark();
        let mut pill = PillWindow::new(&dir.0).unwrap();
        let horizontal = bar_anchor(Dock::Bottom, 236);
        let vertical = bar_anchor(Dock::Left, 48);

        let listening = voice::View { phase: voice::Phase::Listening, level: 0.4, text: String::new() };
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(listening.clone()));
        assert!(!pill.covers_pill() && !pill.hides_pill() && pill.in_voice());

        pill.click(&gfx, &theme, horizontal, 10.0);
        assert!(!pill.input_open() && pill.in_voice());

        pill.voice_ask(1, "hi".into(), false);
        let thinking = voice::View { phase: voice::Phase::Thinking, level: 0.0, text: "hi".into() };
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(thinking));
        assert!(pill.covers_pill() && !pill.hides_pill());

        pill.dismiss_voice();
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(listening.clone()));
        assert!(!pill.covers_pill() && !pill.hides_pill());

        pill.set_voice(&gfx, &theme, Some(vertical), Some(listening));
        assert!(pill.covers_pill() && pill.hides_pill());

        pill.set_voice(&gfx, &theme, Some(vertical), None);
        assert!(!pill.covers_pill() && !pill.hides_pill() && !pill.in_voice());
    }

    #[test]
    fn voice_to_chat_hides_streaming_and_text_cards_but_keeps_failures_and_widgets() {
        if std::env::var_os("ECHO_TEST").is_none() {
            return;
        }
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDir(std::env::temp_dir().join(format!("echo-pill-voice-chat-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let gfx = Gfx::new().expect("gfx");
        let theme = Theme::dark();
        let mut pill = PillWindow::new(&dir.0).unwrap();
        let horizontal = bar_anchor(Dock::Bottom, 236);
        let vertical = bar_anchor(Dock::Left, 48);
        let thinking = voice::View { phase: voice::Phase::Thinking, level: 0.0, text: "why".into() };
        let speaking = voice::View { phase: voice::Phase::Speaking, level: 0.0, text: "why".into() };

        // Horizontal inline bar: streaming and worded reply never open a card above the pill.
        pill.voice_ask(1, "why".into(), true);
        let id = pill.test_live_id().unwrap();
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(thinking.clone()));
        assert!(!pill.covers_pill() && !pill.has_test_panel());
        pill.handle_test_reply(Reply::Delta { id, text: "Because ".into() });
        pill.update(&gfx, &theme);
        assert!(!pill.covers_pill() && !pill.has_test_panel());
        pill.handle_test_reply(Reply::Done { id, text: "Because.".into(), session: Some("sess-1".into()) });
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(speaking.clone()));
        assert!(!pill.covers_pill() && !pill.has_test_panel());
        assert_eq!(pill.take_voice_reply(), Some((1, VoiceReply::Text("Because.".into()))));
        assert_eq!(pill.take_voice_chat_session().as_deref(), Some("sess-1"));
        pill.set_voice(&gfx, &theme, Some(horizontal), None);
        assert!(!pill.covers_pill() && !pill.in_voice());

        // Vertical bar: voice pill window stays visible, but the answer card panel stays hidden.
        pill.voice_ask(2, "why".into(), true);
        let id = pill.test_live_id().unwrap();
        pill.set_voice(&gfx, &theme, Some(vertical), Some(thinking.clone()));
        assert!(pill.covers_pill() && pill.hides_pill() && !pill.has_test_panel());
        pill.handle_test_reply(Reply::Delta { id, text: "Part".into() });
        pill.update(&gfx, &theme);
        assert!(!pill.has_test_panel());
        pill.handle_test_reply(Reply::Done { id, text: "Full".into(), session: Some("sess-2".into()) });
        pill.set_voice(&gfx, &theme, Some(vertical), Some(speaking));
        assert!(pill.covers_pill() && !pill.has_test_panel());
        assert_eq!(pill.take_voice_reply(), Some((2, VoiceReply::Text("Full".into()))));
        assert_eq!(pill.take_voice_chat_session().as_deref(), Some("sess-2"));
        pill.set_voice(&gfx, &theme, Some(vertical), None);
        assert!(!pill.covers_pill());

        // Failure still shows its card above the pill even when TTS does not speak.
        pill.voice_ask(3, "why".into(), true);
        let id = pill.test_live_id().unwrap();
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(thinking.clone()));
        assert!(!pill.covers_pill());
        pill.handle_test_reply(Reply::Failed { id, message: "No connection".into() });
        pill.set_voice(&gfx, &theme, Some(horizontal), None);
        assert!(pill.covers_pill() && !pill.hides_pill() && pill.has_test_panel());
        assert_eq!(pill.take_voice_reply(), Some((3, VoiceReply::Failed("No connection".into()))));
        pill.close();

        // Confirmation widget still appears above the pill when TTS does not speak.
        pill.voice_ask(4, "/ping 8.8.8.8".into(), true);
        let id = pill.test_live_id().unwrap();
        pill.set_voice(&gfx, &theme, Some(horizontal), Some(thinking));
        assert!(!pill.covers_pill());
        pill.handle_test_reply(Reply::WidgetReady {
            id,
            widget: Box::new(Widget::Terminal {
                command: "ping 8.8.8.8".into(),
                lines: Vec::new(),
                status: TermStatus::Ready,
                plan: None,
            }),
            effect: None,
            settings_changed: false,
        });
        pill.set_voice(&gfx, &theme, Some(horizontal), None);
        assert!(pill.covers_pill() && pill.has_test_panel());
        assert!(matches!(pill.take_voice_reply(), Some((4, VoiceReply::Failed(_)))));
        pill.close();
    }
}
