//! Multi-line text editor over `echo_core::editor`: soft wrap, selection, mouse/drag/multi-click, scroll, IME.

use crate::canvas::{Canvas, TextAlign, TextOpts, TextStyle};
use crate::geom::{Point, Rect};
use crate::ids::WidgetId;
use crate::input::{Button, Ime, Key, KeyPress};
use crate::interact::Event;
use crate::layout::Size;
use crate::record::{Cursor, MotionKind, Role};
use crate::scroll::ScrollModel;
use crate::ui::{Response, Spec, Ui};
use echo_core::editor::{Changed, Editor, Pos, TextMeasure, WrapLayout};
use echo_core::textbox::char_to_byte;
use std::ops::Range;

const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;
const CARET_W: f32 = 1.5;
const DOUBLE_CLICK_MS: u64 = 500;
const DOUBLE_CLICK_DIST: f32 = 4.0;
const MAX_A11Y_VALUE_CHARS: usize = 8192;

#[derive(Clone, Copy, Debug, Default)]
pub struct EditorOpts<'a> {
    pub placeholder: &'a str,
    pub submit_on_enter: bool,
}

#[derive(Clone, Debug, Default)]
pub struct EditorResponse {
    pub response: Response,
    /// Committed or preedit text changed.
    pub changed: bool,
    /// Enter outside IME composition when `submit_on_enter` is enabled.
    pub submitted: bool,
    /// Ctrl+C / Ctrl+X: the host puts this on the clipboard.
    pub copied: Option<String>,
    /// Caret position, for the IME candidate window.
    pub caret_rect: Rect,
    /// The caret is on the first / last row as wrapped: Up / Down have nowhere to go.
    pub at_first_row: bool,
    pub at_last_row: bool,
}

/// Tells single, double and triple clicks apart.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickTracker {
    last_serial: u32,
    last_ms: u64,
    last_pos: Point,
    count: u8,
}

impl ClickTracker {
    /// Which click in a row the press number `serial` is: 1, 2 or 3.
    pub fn register(&mut self, serial: u32, pos: Point, now: u64) -> u8 {
        if serial == self.last_serial && serial != 0 {
            return self.count.max(1);
        }
        if self.last_serial != 0
            && now.saturating_sub(self.last_ms) <= DOUBLE_CLICK_MS
            && pos.dist(self.last_pos) <= DOUBLE_CLICK_DIST
        {
            self.count = match self.count {
                1 => 2,
                2 => 3,
                _ => 1,
            };
        } else {
            self.count = 1;
        }
        self.last_serial = serial;
        self.last_ms = now;
        self.last_pos = pos;
        self.count
    }
}

#[derive(Clone, Debug, Default)]
enum DragMode {
    #[default]
    None,
    Char(Pos),
    Word(Range<Pos>),
    Line(Range<Pos>),
}

#[derive(Clone, Debug, Default)]
pub struct EditorState {
    pub editor: Editor,
    pub scroll: ScrollModel,
    layout: WrapLayout,
    click: ClickTracker,
    drag: DragMode,
    thumb_start: f32,
}

impl EditorState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_text(text: &str) -> Self {
        Self { editor: Editor::from_text(text), ..Self::default() }
    }
}

struct CanvasMeasure<'a> {
    canvas: &'a mut dyn Canvas,
    style: TextStyle,
    line_h: f32,
}

impl TextMeasure for CanvasMeasure<'_> {
    fn measure_width(&mut self, text: &str) -> f32 {
        self.canvas.measure_text(text, &self.style).x
    }

    fn line_height(&mut self) -> f32 {
        self.line_h
    }
}

fn edit_key(
    state: &mut EditorState,
    press: KeyPress,
    visible_rows: usize,
    opts: EditorOpts<'_>,
    measurer: &mut dyn TextMeasure,
    out: &mut EditorResponse,
) -> (bool, bool) {
    if state.editor.is_composing() {
        return (false, false);
    }
    let (shift, ctrl, alt) = (press.mods.shift, press.mods.ctrl, press.mods.alt);
    let mut text_changed = false;
    let mut moved = true;
    let ed = &mut state.editor;
    match press.key {
        Key::Left if ctrl && !alt => drop(ed.word_left(shift)),
        Key::Right if ctrl && !alt => drop(ed.word_right(shift)),
        Key::Left => drop(ed.left(shift)),
        Key::Right => drop(ed.right(shift)),
        Key::Up => drop(ed.move_up(&state.layout, shift, measurer)),
        Key::Down => drop(ed.move_down(&state.layout, shift, measurer)),
        Key::Home if ctrl && !alt => drop(ed.doc_start(shift)),
        Key::End if ctrl && !alt => drop(ed.doc_end(shift)),
        Key::Home => drop(ed.home_visual(&state.layout, shift)),
        Key::End => drop(ed.end_visual(&state.layout, shift)),
        Key::PageUp => drop(ed.page_up(&state.layout, visible_rows, shift, measurer)),
        Key::PageDown => drop(ed.page_down(&state.layout, visible_rows, shift, measurer)),
        Key::Backspace if ctrl && !alt => text_changed = ed.delete_word_left() == Changed::Text,
        Key::Delete if ctrl && !alt => text_changed = ed.delete_word_right() == Changed::Text,
        Key::Backspace => text_changed = ed.backspace() == Changed::Text,
        Key::Delete => text_changed = ed.delete() == Changed::Text,
        Key::Enter if opts.submit_on_enter && !shift && !ctrl && !alt => {
            out.submitted = true;
            moved = false;
        }
        Key::Enter => text_changed = ed.insert("\n") == Changed::Text,
        Key::Char(c) if ctrl && !alt => match c.to_ascii_lowercase() {
            'a' => {
                ed.select_all();
                moved = false;
            }
            'c' if ed.has_selection() => {
                out.copied = Some(ed.copy());
                moved = false;
            }
            'x' if ed.has_selection() => {
                let (copied, ch) = ed.cut();
                out.copied = Some(copied);
                text_changed = ch == Changed::Text;
            }
            'z' if shift => text_changed = ed.redo() == Changed::Text,
            'z' => text_changed = ed.undo() == Changed::Text,
            'y' => text_changed = ed.redo() == Changed::Text,
            _ => moved = false,
        },
        _ => moved = false,
    }
    (text_changed, moved || text_changed)
}

fn hit_pos(
    editor: &Editor,
    layout: &WrapLayout,
    inner: Rect,
    scroll_y: f32,
    p: Point,
    measurer: &mut dyn TextMeasure,
) -> (Pos, bool) {
    let lh = layout.line_height().max(1.0);
    let max_row = layout.total_rows().saturating_sub(1);
    let rel_y = p.y - inner.y + scroll_y;
    let row = if rel_y <= 0.0 { 0 } else { (rel_y / lh).floor().clamp(0.0, max_row as f32) as usize };
    layout.visual_to_pos(row, p.x - inner.x, |l| editor.display_line(l), measurer)
}

fn apply_click(state: &mut EditorState, count: u8, pos: Pos, upstream: bool, shift: bool) {
    match count {
        2 => {
            let r = state.editor.word_range_at(pos);
            state.editor.set_selection(r.start, r.end);
            state.drag = DragMode::Word(r);
        }
        3 => {
            let r = state.editor.line_range(pos.line);
            state.editor.set_selection(r.start, r.end);
            state.drag = DragMode::Line(r);
        }
        _ => {
            let anchor = if shift { state.editor.anchor() } else { pos };
            state.editor.set_selection_with_affinity(anchor, pos, upstream);
            state.drag = DragMode::Char(anchor);
        }
    }
}

fn apply_drag(state: &mut EditorState, to: Pos, upstream: bool) {
    match &state.drag {
        DragMode::Char(anchor) => {
            state.editor.set_selection_with_affinity(*anchor, to, upstream);
        }
        DragMode::Word(base) => {
            let tw = state.editor.word_range_at(to);
            let (a, h) = if to < base.start {
                (base.end, tw.start)
            } else if to > base.end {
                (base.start, tw.end)
            } else {
                (base.start, base.end)
            };
            state.editor.set_selection(a, h);
        }
        DragMode::Line(base) => {
            let tl = state.editor.line_range(to.line);
            let (a, h) = match to.line.cmp(&base.start.line) {
                std::cmp::Ordering::Less => (base.end, tl.start),
                std::cmp::Ordering::Greater => (base.start, tl.end),
                std::cmp::Ordering::Equal => (base.start, base.end),
            };
            state.editor.set_selection(a, h);
        }
        DragMode::None => {}
    }
}

impl<A: Clone> Ui<'_, A> {
    pub fn editor(&mut self, name: &str, state: &mut EditorState, height: f32, placeholder: &str) -> EditorResponse {
        let rect = self.alloc(Size::FILL, Size::Fixed(height));
        self.editor_at(rect, name, state, placeholder)
    }

    pub fn editor_at(&mut self, rect: Rect, name: &str, state: &mut EditorState, placeholder: &str) -> EditorResponse {
        self.editor_with(rect, name, state, EditorOpts { placeholder, submit_on_enter: false })
    }

    pub fn editor_with(
        &mut self,
        rect: Rect,
        name: &str,
        state: &mut EditorState,
        opts: EditorOpts<'_>,
    ) -> EditorResponse {
        let t = self.theme();
        let style = t.font_body;
        let line_h = self.measure("Ag", &style).y.max(1.0);
        let id: WidgetId = self.make_id(name);
        let thumb_id = self.child_id(id, "thumb");
        let inner =
            Rect::new(rect.x + PAD_X, rect.y + PAD_Y, (rect.w - 2.0 * PAD_X).max(1.0), (rect.h - 2.0 * PAD_Y).max(1.0));
        let mut out = EditorResponse::default();
        let enabled = !self.is_disabled();
        let now = self.input().time_ms;
        let mut reveal_caret = false;

        {
            let mut m = CanvasMeasure { canvas: self.canvas(), style, line_h };
            state.layout.sync(&state.editor, inner.w, &mut m);
        }
        state.scroll.set_extent(state.layout.content_height(), inner.h);
        let visible_rows = (inner.h / line_h).floor().max(1.0) as usize;

        for e in self.events() {
            match e {
                Event::Scroll { id: s, delta } if *s == id => state.scroll.wheel(delta.y, now),
                Event::DragStart { id: d, .. } if *d == thumb_id => state.thumb_start = state.scroll.offset(),
                Event::DragMove { id: d, delta, .. } if *d == thumb_id => {
                    let track = rect.h - state.scroll.thumb(rect).map_or(0.0, |tr| tr.h);
                    if track > 0.0 {
                        let to = state.thumb_start + delta.y * state.scroll.max() / track;
                        state.scroll.scroll_to(to);
                    }
                }
                _ => {}
            }
        }

        if enabled {
            let events = self.events();
            let input = self.input();
            let interaction = self.interaction();
            let mut m = CanvasMeasure { canvas: self.canvas(), style, line_h };
            for e in events {
                match e {
                    Event::Text { id: i, text, paste } if *i == id => {
                        let ch = if *paste { state.editor.paste(text) } else { state.editor.insert(text) };
                        out.changed |= ch == Changed::Text;
                        reveal_caret = true;
                    }
                    Event::Ime { id: i, ime } if *i == id => {
                        let ch = match ime {
                            Ime::Update { text, cursor } => state.editor.set_composition(text, *cursor),
                            Ime::Commit(text) => state.editor.commit_composition(text),
                            Ime::Cancel => state.editor.cancel_composition(),
                        };
                        out.changed |= ch == Changed::Text;
                        reveal_caret = true;
                    }
                    Event::Key { id: k, key } if *k == Some(id) => {
                        let (tc, mv) = edit_key(state, *key, visible_rows, opts, &mut m, &mut out);
                        out.changed |= tc;
                        reveal_caret |= mv;
                    }
                    _ => {}
                }
            }

            let scroll_y = state.scroll.offset();
            let origin = interaction.press_origin(id);
            if let (Some((o, serial)), Some(p)) = (origin, input.pointer) {
                let fresh = serial != state.click.last_serial;
                if fresh || input.pressed(Button::Left) {
                    let count = state.click.register(serial, o, now);
                    let (pos, up) = hit_pos(&state.editor, &state.layout, inner, scroll_y, o, &mut m);
                    apply_click(state, count, pos, up, input.mods.shift);
                    reveal_caret = true;
                } else if interaction.is_dragging(id) {
                    let (to, up) = hit_pos(&state.editor, &state.layout, inner, scroll_y, p, &mut m);
                    apply_drag(state, to, up);
                    reveal_caret = true;
                }
            } else if input.pressed(Button::Left) {
                let click = events.iter().find_map(|e| match e {
                    Event::Click { id: c, pos, button: Button::Left, keyboard: false, .. } if *c == id => Some(*pos),
                    _ => None,
                });
                if let Some(p) = click {
                    let serial = interaction.press_serial();
                    let count = state.click.register(serial, p, now);
                    let (pos, up) = hit_pos(&state.editor, &state.layout, inner, scroll_y, p, &mut m);
                    apply_click(state, count, pos, up, input.mods.shift);
                    reveal_caret = true;
                }
            }
        }

        if state.scroll.advance(now) {
            self.motion(id, rect, MotionKind::Scroll { velocity: state.scroll.velocity() });
        }

        let caret_vp = {
            let mut m = CanvasMeasure { canvas: self.canvas(), style, line_h };
            state.layout.sync(&state.editor, inner.w, &mut m);
            let caret = state.editor.display_caret();
            let line_str = state.editor.display_line(caret.line);
            state.layout.pos_to_visual(caret, state.editor.affinity_upstream(), &line_str, &mut m)
        };
        state.scroll.set_extent(state.layout.content_height(), inner.h);
        if reveal_caret {
            let caret_top = caret_vp.row as f32 * line_h;
            let caret_bottom = caret_top + line_h;
            if caret_top < state.scroll.offset() {
                state.scroll.scroll_to(caret_top);
            } else if caret_bottom > state.scroll.offset() + inner.h {
                state.scroll.scroll_to(caret_bottom - inner.h);
            }
        }

        let mut spec: Spec<A> = Spec::focusable(Role::Edit, name);
        spec.cursor = Cursor::IBeam;
        spec.draggable = true;
        spec.scroll = true;
        if state.editor.total_chars() <= MAX_A11Y_VALUE_CHARS {
            spec.value = Some(state.editor.text());
        }
        let r = self.widget(id, rect, spec);
        out.response = r;

        let look = t.field.look(r.enabled, false, r.hovered, false);
        let look = if r.focused { t.field.focused } else { look };
        self.fill(rect, t.radius_md, look.fill);
        self.stroke(rect, t.radius_md, 1.0, look.border);

        let scroll_y = state.scroll.offset();
        let caret_rect =
            Rect::new(inner.x + caret_vp.x, inner.y + caret_vp.row as f32 * line_h - scroll_y, CARET_W, line_h);
        out.caret_rect = caret_rect;
        out.at_first_row = caret_vp.row == 0;
        out.at_last_row = caret_vp.row + 1 >= state.layout.total_rows();

        let preedit = state.editor.composition_range();
        let paint = PaintCtx {
            inner,
            scroll_y,
            line_h,
            style,
            text_color: look.text,
            focused: r.focused,
            preedit: preedit.as_ref(),
        };
        let clip = Rect::new(inner.x, inner.y, inner.w + CARET_W, inner.h);
        self.clip(clip, 0.0, |ui| {
            if state.editor.is_empty() && preedit.is_none() {
                let c = ui.tint(t.text_dim);
                ui.draw_text(
                    opts.placeholder,
                    Rect::new(inner.x, inner.y, inner.w, line_h),
                    &style,
                    c,
                    TextOpts { ellipsis: true, ..TextOpts::default() },
                );
            } else {
                paint_rows(ui, state, &paint);
            }
            if r.focused && ui.static_carets() && caret_rect.bottom() > inner.y && caret_rect.y < inner.bottom() {
                ui.fill(caret_rect, 0.0, t.text);
            }
        });

        self.scroll_thumb(id, rect, &state.scroll);
        if r.focused {
            self.motion(id, caret_rect, MotionKind::CaretBlink);
        }
        out
    }
}

struct PaintCtx<'a> {
    inner: Rect,
    scroll_y: f32,
    line_h: f32,
    style: TextStyle,
    text_color: crate::geom::Color,
    focused: bool,
    preedit: Option<&'a Range<Pos>>,
}

struct RowSel<'a> {
    info: &'a echo_core::editor::VisualRowInfo,
    line_str: &'a str,
    sel: &'a Range<Pos>,
    y: f32,
    color: crate::geom::Color,
}

fn paint_rows<A: Clone>(ui: &mut Ui<'_, A>, state: &EditorState, ctx: &PaintCtx<'_>) {
    let t = ui.theme();
    let sel = state.editor.selection();
    let show_sel = ctx.focused && ctx.preedit.is_none() && !sel.is_empty();
    let text_opts = TextOpts { align: TextAlign::Start, ellipsis: false };
    let first_row = (ctx.scroll_y / ctx.line_h).floor().max(0.0) as usize;
    let last_row = ((ctx.scroll_y + ctx.inner.h) / ctx.line_h).ceil().max(0.0) as usize;
    let last_row = last_row.min(state.layout.total_rows());

    for vr in first_row..last_row {
        let Some(info) = state.layout.row_info(vr) else { continue };
        let y = ctx.inner.y + vr as f32 * ctx.line_h - ctx.scroll_y;
        let line_str = state.editor.display_line(info.line).into_owned();

        if show_sel {
            let row_sel = RowSel { info: &info, line_str: &line_str, sel: &sel, y, color: t.selection };
            paint_row_selection(ui, ctx, &row_sel);
        }

        let row_slice = &line_str[info.start_byte..info.end_byte];
        if !row_slice.is_empty() {
            ui.draw_text(
                row_slice,
                Rect::new(ctx.inner.x, y, info.width.max(ctx.inner.w), ctx.line_h),
                &ctx.style,
                ctx.text_color,
                text_opts,
            );
        }

        if let Some(cr) = ctx.preedit {
            if cr.start.line == info.line && cr.start.col < info.end_col && cr.end.col > info.start_col {
                let sc = cr.start.col.max(info.start_col);
                let ec = cr.end.col.min(info.end_col);
                let ax = ui.measure(&line_str[info.start_byte..char_to_byte(&line_str, sc)], &ctx.style).x;
                let bx = ui.measure(&line_str[info.start_byte..char_to_byte(&line_str, ec)], &ctx.style).x;
                let uy = y + ctx.line_h;
                ui.line(Point::new(ctx.inner.x + ax, uy), Point::new(ctx.inner.x + bx, uy), 1.0, ctx.text_color);
            }
        }
    }
}

fn paint_row_selection<A: Clone>(ui: &mut Ui<'_, A>, ctx: &PaintCtx<'_>, row: &RowSel<'_>) {
    let info = row.info;
    let sel = row.sel;
    let row_start = Pos::new(info.line, info.start_col);
    let row_end = Pos::new(info.line, info.end_col);
    if sel.end <= row_start && !(sel.end.line > info.line && info.is_last_in_line) {
        return;
    }
    if sel.start > row_end || (sel.start == row_end && !(sel.end.line > info.line && info.is_last_in_line)) {
        return;
    }
    if sel.end == row_start {
        return;
    }

    let sc = if sel.start.line < info.line { info.start_col } else { sel.start.col.max(info.start_col) };
    let ec = if sel.end.line > info.line { info.end_col } else { sel.end.col.min(info.end_col) };
    let extra = if sel.end.line > info.line && info.is_last_in_line { 4.0 } else { 0.0 };
    if sc < ec {
        let ax = ui.measure(&row.line_str[info.start_byte..char_to_byte(row.line_str, sc)], &ctx.style).x;
        let bx = ui.measure(&row.line_str[info.start_byte..char_to_byte(row.line_str, ec)], &ctx.style).x;
        ui.fill(Rect::new(ctx.inner.x + ax, row.y, (bx - ax + extra).max(0.0), ctx.line_h), 2.0, row.color);
    } else if extra > 0.0 {
        ui.fill(Rect::new(ctx.inner.x + info.width, row.y, extra, ctx.line_h), 2.0, row.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{DrawOp, RecordingCanvas};
    use crate::input::{Input, Mods};
    use crate::theme::{HighContrast, Theme};
    use crate::ui::Session;

    fn run_frame(
        s: &mut Session<()>,
        state: &mut EditorState,
        input: Input,
        opts: EditorOpts<'_>,
    ) -> (EditorResponse, RecordingCanvas) {
        let mut rc = RecordingCanvas::new();
        let mut out = EditorResponse::default();
        let bounds = Rect::new(0.0, 0.0, 220.0, 120.0);
        s.run(&mut rc, &Theme::dark(), 1.0, &input, bounds, |ui| {
            ui.set_static_carets(true);
            out = ui.editor_with(Rect::new(0.0, 0.0, 200.0, 80.0), "chat", state, opts);
        });
        (out, rc)
    }

    #[test]
    fn enter_submits_in_chat_mode_and_shift_enter_inserts_newline() {
        let mut s = Session::new();
        let mut state = EditorState::new();
        let opts = EditorOpts { placeholder: "Ask Echo", submit_on_enter: true };
        run_frame(&mut s, &mut state, Input::default(), opts);

        run_frame(
            &mut s,
            &mut state,
            Input::at(Point::new(20.0, 20.0)).press(Button::Left).release(Button::Left),
            opts,
        );
        let (r, _) = run_frame(&mut s, &mut state, Input::default().with_text("hi"), opts);
        assert!(r.changed);
        assert!(!r.submitted);

        let (r, _) = run_frame(&mut s, &mut state, Input::default().with_key(KeyPress::shift(Key::Enter)), opts);
        assert!(r.changed);
        assert!(!r.submitted);

        run_frame(&mut s, &mut state, Input::default().with_text("there"), opts);
        assert_eq!(state.editor.text(), "hi\nthere");

        let (r, _) = run_frame(&mut s, &mut state, Input::default().with_key(KeyPress::plain(Key::Enter)), opts);
        assert!(r.submitted);
        assert_eq!(state.editor.text(), "hi\nthere");
    }

    #[test]
    fn click_double_click_triple_click_and_drag_select() {
        let mut s = Session::new();
        let mut state = EditorState::from_text("hello world\nsecond line");
        let opts = EditorOpts::default();
        // Initial frame to establish hit rect.
        run_frame(&mut s, &mut state, Input::default(), opts);

        // Inside "world" on row 0: PAD_X=10, "hello "=6 chars * 6.5 = 39 -> x = 10 + 39 + 15 = 64.
        let p = Point::new(64.0, 14.0);
        run_frame(&mut s, &mut state, Input::at(p).press(Button::Left).release(Button::Left).at_time(100), opts);
        assert!(!state.editor.has_selection());

        // Double click -> selects "world".
        run_frame(&mut s, &mut state, Input::at(p).press(Button::Left).release(Button::Left).at_time(250), opts);
        assert_eq!(state.editor.copy(), "world");

        // Triple click -> selects entire first line including '\n'.
        run_frame(&mut s, &mut state, Input::at(p).press(Button::Left).release(Button::Left).at_time(400), opts);
        assert_eq!(state.editor.copy(), "hello world\n");

        // Drag selection from start of line 0 to line 1.
        let start = Point::new(10.0, 14.0);
        let end = Point::new(40.0, 32.0);
        run_frame(&mut s, &mut state, Input::at(start).press(Button::Left).at_time(1200), opts);
        run_frame(&mut s, &mut state, Input::at(end).hold(Button::Left).at_time(1220), opts);
        run_frame(&mut s, &mut state, Input::at(end).release(Button::Left).at_time(1240), opts);
        assert!(state.editor.copy().starts_with("hello world\nsec"));
    }

    #[test]
    fn paste_scrolls_to_cursor_and_wheel_scrolls_without_snapping_back() {
        let mut s = Session::new();
        let mut state = EditorState::new();
        let opts = EditorOpts::default();
        run_frame(&mut s, &mut state, Input::default(), opts);
        run_frame(
            &mut s,
            &mut state,
            Input::at(Point::new(20.0, 20.0)).press(Button::Left).release(Button::Left),
            opts,
        );

        let lines: String = (0..30).map(|i| format!("row {i}\n")).collect();
        run_frame(&mut s, &mut state, Input::default().with_paste(&lines), opts);
        assert!(state.scroll.offset() > 0.0);

        // Move to top -> scrolls back to 0.
        let ctrl_home = KeyPress { key: Key::Home, mods: Mods { ctrl: true, ..Mods::default() } };
        run_frame(&mut s, &mut state, Input::default().with_key(ctrl_home), opts);
        assert_eq!(state.scroll.offset(), 0.0);

        // Wheel scroll down -> stays scrolled even though caret is at (0, 0).
        run_frame(&mut s, &mut state, Input::at(Point::new(50.0, 40.0)).with_wheel(0.0, 2.0).at_time(10), opts);
        run_frame(&mut s, &mut state, Input::default().at_time(200), opts);
        assert!(state.scroll.offset() > 0.0);
    }

    #[test]
    fn ime_preedit_draws_underline_and_renders_across_themes() {
        let mut s = Session::new();
        let mut state = EditorState::from_text("Ехо ");
        let opts = EditorOpts::default();
        run_frame(&mut s, &mut state, Input::default(), opts);
        run_frame(
            &mut s,
            &mut state,
            Input::at(Point::new(20.0, 20.0)).press(Button::Left).release(Button::Left),
            opts,
        );

        let (r, rc) = run_frame(
            &mut s,
            &mut state,
            Input::default().with_ime(Ime::Update { text: "тест".into(), cursor: 2 }),
            opts,
        );
        assert!(r.changed);
        assert!(rc.count(|op| matches!(op, DrawOp::Line { .. })) >= 1);

        // Smoke-check all themes draw cleanly.
        for theme in [Theme::dark(), Theme::light(), Theme::midnight(), Theme::high_contrast(HighContrast::black())] {
            let mut rc = RecordingCanvas::new();
            let mut ts = Session::<()>::new();
            ts.run(&mut rc, &theme, 1.0, &Input::default(), Rect::new(0.0, 0.0, 220.0, 100.0), |ui| {
                ui.editor("e", &mut EditorState::from_text("Line 1\nLine 2"), 80.0, "Hint");
            });
            assert!(!rc.ops.is_empty());
        }
    }
}
