//! A copied text on the card: read, scrolled, selected with the mouse, its links opened. It is
//! shown as it is, never as markdown.

use std::collections::HashMap;
use std::ops::Range;

use echo_core::clip::reader::{drawn, Reader};
use echo_ui::{
    Button, ClickTracker, Cursor, Event, Insets, Point, Rect, Role, Spec, TextOpts, TextStyle, Ui, WidgetId,
};

use super::view::Msg;

pub const LINE: f32 = 20.0;
const PAD: f32 = 12.0;
/// One notch of the wheel.
const NOTCH: f32 = 3.0 * LINE;
/// A screen reader gets this much of a text, characters.
const SPOKEN: usize = 8192;

#[derive(Default)]
pub struct TextView {
    pub reader: Reader,
    pub offset: f32,
    /// It was clicked last: Ctrl+A is about it and not about the search.
    pub active: bool,
    /// Where it was painted; empty when it was not.
    area: Rect,
    /// Pieces of links in sight.
    links: Vec<(Rect, usize)>,
    clicks: ClickTracker,
    /// The press under way or just over: its number, which click in a row, with Shift.
    press: (u32, u8, bool),
    /// The button is down on the text.
    held: bool,
    /// The pointer pulls the text along beyond its edge.
    pulled: bool,
    /// Milliseconds of the last pull.
    ticked: u64,
    widths: HashMap<char, f32>,
}

/// Width of a piece, the spaces at its end too: Windows does not count those.
fn measure<A: Clone>(ui: &mut Ui<'_, A>, piece: &str, style: &TextStyle) -> f32 {
    let mut text = drawn(piece);
    if !text.ends_with(char::is_whitespace) {
        return if text.is_empty() { 0.0 } else { ui.measure(&text, style).x };
    }
    text.push('.');
    ui.measure(&text, style).x - ui.measure(".", style).x
}

fn at_link(links: &[(Rect, usize)], at: Point) -> Option<usize> {
    links.iter().find(|(r, _)| r.contains(at)).map(|l| l.1)
}

impl TextView {
    /// The entry on the card: its key, text, and whether that is only the beginning.
    pub fn show(&mut self, text: Option<(u64, &str, bool)>) {
        if self.reader.show(text) {
            (self.offset, self.active) = (0.0, false);
            self.links.clear();
        }
    }

    /// Before each paint: what is not painted again takes no clicks.
    pub fn forget_place(&mut self) {
        self.area = Rect::default();
    }

    pub fn contains(&self, at: Point) -> bool {
        self.area.contains(at)
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Ends the press; true when there was one.
    pub fn let_go(&mut self) -> bool {
        self.pulled = false;
        std::mem::take(&mut self.held)
    }

    /// It wants another frame soon.
    pub fn is_pulled(&self) -> bool {
        self.pulled
    }

    fn inner(&self) -> Rect {
        self.area.deflate(Insets::all(PAD))
    }

    fn max_offset(&self) -> f32 {
        let lines = self.reader.rows().len() + usize::from(self.reader.is_partial());
        (lines as f32 * LINE - self.inner().h).max(0.0)
    }

    /// Scrolls by the wheel; false when all of it is in sight.
    pub fn wheel(&mut self, notches: f32) -> bool {
        let max = self.max_offset();
        self.offset = (self.offset - notches * NOTCH).clamp(0.0, max);
        max > 0.0
    }

    /// What the link under `at` opens.
    pub fn link_at(&self, at: Point) -> Option<String> {
        at_link(&self.links, at).map(|l| self.reader.target(l))
    }

    fn place<A: Clone>(&self, ui: &mut Ui<'_, A>, at: Point, style: &TextStyle) -> usize {
        let inner = self.inner();
        // Beyond the edge the nearest line in sight counts; pulling brings the others.
        let y = at.y.clamp(self.area.y, self.area.bottom() - 1.0) - inner.y + self.offset;
        self.reader.place((y / LINE).max(0.0) as usize, at.x - inner.x, |s| measure(ui, s, style))
    }

    fn pull(&mut self, at: Point, now: u64) {
        let beyond = (at.y - self.area.bottom()).max(0.0) - (self.area.y - at.y).max(0.0);
        let to = if beyond == 0.0 {
            self.offset
        } else {
            let seconds = if self.pulled { now.saturating_sub(self.ticked).min(100) as f32 / 1000.0 } else { 0.016 };
            (self.offset + (beyond * 12.0 + 80.0 * beyond.signum()) * seconds).clamp(0.0, self.max_offset())
        };
        self.pulled = beyond != 0.0 && to != (if beyond > 0.0 { self.max_offset() } else { 0.0 });
        (self.offset, self.ticked) = (to, now);
    }

    /// The mouse on the text. Returns the link that was clicked.
    fn mouse<A: Clone>(&mut self, ui: &mut Ui<'_, A>, id: WidgetId, style: &TextStyle) -> Option<usize> {
        let (input, press) = (ui.input(), ui.interaction().press_origin(id));
        self.held = press.is_some();
        if let Some((origin, serial)) = press.filter(|_| input.pressed(Button::Left)) {
            let count = self.clicks.register(serial, origin, input.time_ms);
            self.press = (serial, count, input.mods.shift);
            self.active = true;
            let at = self.place(ui, origin, style);
            self.reader.press(at, count, input.mods.shift);
        }
        match input.pointer.filter(|_| ui.interaction().is_dragging(id)) {
            Some(to) => {
                self.pull(to, input.time_ms);
                let at = self.place(ui, to, style);
                self.reader.reach(at);
            }
            None => self.pulled = false,
        }
        let clicked = ui.events().iter().find_map(|e| match e {
            Event::Click { id: i, pos, button: Button::Left, keyboard: false, .. } if *i == id => Some(*pos),
            _ => None,
        })?;
        // The second click of a double one takes the word instead.
        let plain = self.press.1 == 1 && !self.press.2;
        at_link(&self.links, clicked).filter(|_| plain)
    }

    /// Paints it. `field` keeps the keyboard; `covered` is while a menu or a question is open.
    pub fn paint(&mut self, ui: &mut Ui<'_, Msg>, area: Rect, field: Option<WidgetId>, covered: bool) -> Option<Msg> {
        let t = ui.theme();
        let style = t.font_body;
        self.area = area;
        let inner = self.inner();
        let widths = &mut self.widths;
        let dots = ui.measure("..", &style).x;
        self.reader.wrap(inner.w, |c| {
            *widths.entry(c).or_insert_with(|| {
                // Between two dots: a space alone or an accent alone has no width.
                (ui.measure(&format!(".{}.", drawn(c.encode_utf8(&mut [0; 4]))), &style).x - dots).max(0.0)
            })
        });
        let input = ui.input();
        if !covered && (!input.text.is_empty() || input.pressed(Button::Left)) {
            self.active = false;
        }
        let id = ui.make_id("clip-text");
        let clicked = self.mouse(ui, id, &style);
        self.offset = self.offset.clamp(0.0, self.max_offset());

        let count = self.reader.rows().len();
        let first = ((self.offset - PAD).max(0.0) / LINE) as usize;
        let last = (((self.offset + inner.h + PAD) / LINE).ceil() as usize).min(count);
        let top = |row: usize| inner.y + row as f32 * LINE - self.offset;
        // A caret place in a row, as far from the row's beginning as it is drawn.
        let x = |ui: &mut Ui<'_, Msg>, row: &Range<usize>, at: usize| {
            inner.x + measure(ui, &self.reader.text()[row.start..at], &style)
        };
        let mut links = Vec::new();
        for (i, row) in self.reader.rows()[first.min(last)..last].iter().enumerate() {
            for (n, link) in self.reader.links_in(row.clone()) {
                let (from, to) = (x(ui, row, link.start.max(row.start)), x(ui, row, link.end.min(row.end)));
                links.push((Rect::new(from, top(first + i), to - from, LINE), n));
            }
        }
        let hovered = ui.interaction().is_hovered(id) && !covered && !self.held;
        let over = input.pointer.filter(|_| hovered).and_then(|p| at_link(&links, p));

        // The keyboard and screen readers reach the links; the mouse only sees the text above them.
        let mut seen = None;
        for (rect, n) in &links {
            if seen.replace(*n) == Some(*n) {
                continue;
            }
            let target = self.reader.target(*n);
            let link = ui.make_id(&("clip-link", n));
            let shown = rect.intersect(&area);
            if shown.h >= LINE / 2.0 {
                let r = ui.widget(link, shown, Spec::clickable(Role::Link, target.clone(), Msg::OpenLink(target)));
                if r.focus_visible {
                    ui.stroke(rect.inflate(2.0), t.radius_md, 1.5, t.focus_ring);
                }
            }
        }
        let spoken: String = self.reader.text().chars().take(SPOKEN).collect();
        let mut spec: Spec<Msg> = Spec::new(Role::Text, spoken);
        spec.draggable = true;
        spec.focus_as = field;
        spec.cursor = if over.is_some() { Cursor::Hand } else { Cursor::IBeam };
        ui.widget(id, area, spec);

        let selection = self.reader.selection();
        for (i, row) in self.reader.rows()[first.min(last)..last].iter().enumerate() {
            let y = top(first + i);
            let (from, to) = (selection.start.max(row.start), selection.end.min(row.end));
            if from < to || selection.start <= row.end && selection.end > row.end {
                let left = x(ui, row, from.min(row.end));
                // A selected line break shows as a narrow box.
                let more = if selection.end > row.end && self.breaks_after(first + i) { 5.0 } else { 0.0 };
                let right = if from < to { x(ui, row, to) } else { left };
                ui.fill(Rect::new(left, y, right - left + more, LINE), 2.0, t.selection);
            }
            let mut at = row.start;
            let ends = self.reader.links_in(row.clone()).map(|(_, l)| (l.start.max(row.start), l.end.min(row.end)));
            for (start, end) in ends.chain([(row.end, row.end)]) {
                for (piece, ink) in [(at..start, t.text), (start..end, t.accent)] {
                    let text = drawn(&self.reader.text()[piece.clone()]);
                    if text.trim().is_empty() {
                        continue;
                    }
                    // Room to the edge: a letter may lean out of its width.
                    let left = x(ui, row, piece.start);
                    let rect = Rect::new(left, y, (area.right() - left).max(1.0), LINE);
                    ui.draw_text(&text, rect, &style, ink, TextOpts { ellipsis: false, ..Default::default() });
                }
                at = end;
            }
        }
        for (r, n) in &links {
            let y = ui.snap(r.y + 17.5);
            let (width, ink) = if over == Some(*n) { (2.0, t.accent) } else { (1.0, t.accent.mul_alpha(0.7)) };
            ui.fill(Rect::new(r.x, y, r.w, ui.snap(width).max(1.0 / ui.scale())), 0.0, ink);
        }
        if self.reader.is_partial() {
            let rect = Rect::new(inner.x, top(count), inner.w, LINE);
            ui.draw_text("…", rect, &style, t.text_dim, TextOpts::default());
        }
        let max = self.max_offset();
        if max > 0.0 {
            let track = area.h - 8.0;
            let h = (track * inner.h / (inner.h + max)).max(28.0).min(track);
            let y = area.y + 4.0 + (track - h) * self.offset / max;
            ui.fill(Rect::new(area.right() - 6.0, y, 3.0, h), 1.5, t.scroll_thumb);
        }
        self.links = links;
        clicked.map(|l| Msg::OpenLink(self.reader.target(l)))
    }

    /// A line of the text ends after this row, and not only a row of it.
    fn breaks_after(&self, row: usize) -> bool {
        self.reader.rows().get(row + 1).is_some_and(|next| next.start > self.reader.rows()[row].end)
    }
}
