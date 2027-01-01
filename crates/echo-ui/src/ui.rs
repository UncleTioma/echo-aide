//! `Ui`: paints and records in one pass.

use crate::canvas::{Canvas, ImageId, TextOpts, TextStyle};
use crate::geom::{Color, Insets, Point, Rect};
use crate::ids::{hash_with, WidgetId, ROOT};
use crate::input::Input;
use crate::interact::{Event, Interaction};
use crate::layout::{split, CrossAlign, Dir, Flow, Size};
use crate::record::{A11yNode, Cursor, Frame, Hit, MotionDecl, MotionKind, PopupRequest, Role};
use crate::theme::{Shadow, Theme};
use crate::tooltip::Tooltip;
use std::collections::HashMap;
use std::hash::Hash;

/// Everything a pass reads (nothing here is mutated by the view).
pub struct Env<'a, A> {
    pub theme: &'a Theme,
    /// Device px per logical px.
    pub scale: f32,
    pub input: &'a Input,
    pub interaction: &'a Interaction,
    /// Events produced for this frame by `Interaction::step`.
    pub events: &'a [Event<A>],
}

/// What a widget needs to be recorded.
#[derive(Clone, Debug)]
pub struct Spec<A> {
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub action: Option<A>,
    pub focusable: bool,
    pub cursor: Cursor,
    pub draggable: bool,
    pub scroll: bool,
    pub opaque: bool,
    pub checked: Option<bool>,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub range: Option<(f32, f32, f32)>,
    pub tooltip: Option<String>,
    pub focus_as: Option<WidgetId>,
    pub password: bool,
}

impl<A> Spec<A> {
    pub fn new(role: Role, name: impl Into<String>) -> Spec<A> {
        Spec {
            role,
            name: name.into(),
            value: None,
            action: None,
            focusable: false,
            cursor: Cursor::Arrow,
            draggable: false,
            scroll: false,
            opaque: false,
            checked: None,
            selected: false,
            expanded: None,
            range: None,
            tooltip: None,
            focus_as: None,
            password: false,
        }
    }
    /// Focusable, no action: the widget reads its own events.
    pub fn focusable(role: Role, name: impl Into<String>) -> Spec<A> {
        Spec { focusable: true, ..Spec::new(role, name) }
    }
    /// Clickable, focusable, hand cursor.
    pub fn clickable(role: Role, name: impl Into<String>, action: A) -> Spec<A> {
        Spec { action: Some(action), focusable: true, cursor: Cursor::Hand, ..Spec::new(role, name) }
    }
}

/// Visual state and clicks of one widget in this pass.
#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    pub id: Option<WidgetId>,
    pub rect: Rect,
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub focus_visible: bool,
    pub enabled: bool,
    /// Left click or Enter/Space this frame.
    pub clicked: bool,
}

pub struct Ui<'a, A> {
    canvas: &'a mut dyn Canvas,
    env: Env<'a, A>,
    id_stack: Vec<u64>,
    seen: HashMap<u64, u32>,
    flows: Vec<Flow>,
    clips: Vec<Rect>,
    disabled: u32,
    group: Option<WidgetId>,
    a11y_parents: Vec<WidgetId>,
    hits: Vec<Hit<A>>,
    a11y: Vec<A11yNode>,
    motions: Vec<MotionDecl>,
    popups: Vec<PopupRequest>,
    focus_request: Option<WidgetId>,
    /// Hits before this index are behind a modal layer and take no focus.
    modal_from: usize,
    static_carets: bool,
    /// Replaces the body font of fields and closed selects.
    field_font: Option<TextStyle>,
}

impl<'a, A: Clone> Ui<'a, A> {
    /// Runs `view` over `bounds` and returns the record.
    pub fn run(
        canvas: &'a mut dyn Canvas,
        env: Env<'a, A>,
        bounds: Rect,
        view: impl FnOnce(&mut Ui<'a, A>),
    ) -> Frame<A> {
        let mut ui = Ui {
            canvas,
            env,
            id_stack: Vec::new(),
            seen: HashMap::new(),
            flows: vec![Flow::new(bounds, Dir::Column, 0.0, CrossAlign::Start)],
            clips: Vec::new(),
            disabled: 0,
            group: None,
            a11y_parents: Vec::new(),
            hits: Vec::new(),
            a11y: Vec::new(),
            motions: Vec::new(),
            popups: Vec::new(),
            focus_request: None,
            modal_from: 0,
            static_carets: false,
            field_font: None,
        };
        view(&mut ui);
        let focus_order = ui.hits[ui.modal_from..].iter().filter(|h| h.focusable && h.enabled).map(|h| h.id).collect();
        Frame {
            bounds,
            hits: ui.hits,
            focus_order,
            motions: ui.motions,
            a11y_nodes: ui.a11y,
            popups: ui.popups,
            focus_request: ui.focus_request,
        }
    }

    // ---- environment ----
    pub fn theme(&self) -> &'a Theme {
        self.env.theme
    }
    pub fn scale(&self) -> f32 {
        self.env.scale
    }
    pub fn input(&self) -> &'a Input {
        self.env.input
    }
    /// Rounds a logical length to a whole device pixel.
    pub fn snap(&self, v: f32) -> f32 {
        (v * self.env.scale).round() / self.env.scale
    }

    // ---- ids ----
    fn top(&self) -> u64 {
        self.id_stack.last().copied().unwrap_or(ROOT)
    }
    /// Id of `key` below the current path. Repeats of the same key in one parent get an occurrence suffix.
    pub fn make_id<K: Hash + ?Sized>(&mut self, key: &K) -> WidgetId {
        let base = hash_with(self.top(), key);
        let n = self.seen.entry(base).or_insert(0);
        let id = if *n == 0 { base } else { hash_with(base, &*n) };
        *n += 1;
        WidgetId(id)
    }
    /// Id derived from another widget's id; not counted, so it can be computed before the widget is recorded.
    pub fn child_id<K: Hash + ?Sized>(&self, parent: WidgetId, key: &K) -> WidgetId {
        WidgetId(hash_with(parent.0, key))
    }
    /// Id of `key` below the current path without the repeat counter.
    pub fn peek_id<K: Hash + ?Sized>(&self, key: &K) -> WidgetId {
        WidgetId(hash_with(self.top(), key))
    }
    pub fn push_id<K: Hash + ?Sized>(&mut self, key: &K) {
        let id = hash_with(self.top(), key);
        self.id_stack.push(id);
    }
    pub fn pop_id(&mut self) {
        self.id_stack.pop();
    }
    pub fn with_id<K: Hash + ?Sized, R>(&mut self, key: &K, f: impl FnOnce(&mut Self) -> R) -> R {
        self.push_id(key);
        let r = f(self);
        self.pop_id();
        r
    }

    // ---- state scopes ----
    pub fn is_disabled(&self) -> bool {
        self.disabled > 0
    }
    pub fn disabled(&mut self, yes: bool, f: impl FnOnce(&mut Self)) {
        self.disabled += u32::from(yes);
        f(self);
        self.disabled -= u32::from(yes);
    }
    /// Focusable hits recorded inside share arrow-key navigation.
    pub fn focus_group(&mut self, name: &str, f: impl FnOnce(&mut Self)) {
        let prev = self.group;
        self.group = Some(WidgetId(hash_with(self.top(), name)));
        self.push_id(name);
        f(self);
        self.pop_id();
        self.group = prev;
    }
    pub fn clip(&mut self, rect: Rect, radius: f32, f: impl FnOnce(&mut Self)) {
        let eff = self.clips.last().map_or(rect, |c| c.intersect(&rect));
        self.clips.push(eff);
        self.canvas.push_clip(rect, radius);
        f(self);
        self.canvas.pop_clip();
        self.clips.pop();
    }
    pub fn opacity(&mut self, v: f32, f: impl FnOnce(&mut Self)) {
        self.canvas.push_opacity(v);
        f(self);
        self.canvas.pop_opacity();
    }
    /// Gives `text` as tooltip to every hit recorded inside that has none of its own.
    pub fn tooltip_over(&mut self, text: Option<String>, f: impl FnOnce(&mut Self)) {
        let first = self.hits.len();
        f(self);
        if let Some(text) = text {
            for hit in &mut self.hits[first..] {
                hit.tooltip.get_or_insert_with(|| text.clone());
            }
        }
    }
    /// Accessibility container: children recorded inside get it as parent.
    pub fn a11y_group(&mut self, role: Role, name: &str, rect: Rect, f: impl FnOnce(&mut Self)) {
        let id = self.make_id(name);
        self.a11y_text(id, role, name, rect);
        self.a11y_parents.push(id);
        self.with_id(name, f);
        self.a11y_parents.pop();
    }

    // ---- layout ----
    fn flow(&mut self) -> &mut Flow {
        self.flows.last_mut().expect("root flow always present")
    }
    pub fn flow_dir(&self) -> Dir {
        self.flows.last().map_or(Dir::Column, |f| f.dir)
    }
    pub fn alloc(&mut self, w: Size, h: Size) -> Rect {
        self.flow().alloc(w, h)
    }
    pub fn space(&mut self, len: f32) {
        self.flow().space(len);
    }
    /// Unused rest of the current flow.
    pub fn remaining(&self) -> Rect {
        self.flows.last().map_or(Rect::default(), |f| f.remaining())
    }
    /// Lays out `f` inside `rect` as a flow of its own.
    pub fn region(&mut self, rect: Rect, dir: Dir, spacing: f32, align: CrossAlign, f: impl FnOnce(&mut Self)) {
        self.flows.push(Flow::new(rect, dir, spacing, align));
        f(self);
        self.flows.pop();
    }
    /// A horizontal strip of height `h` (full width of the parent) whose children flow left to right.
    pub fn row(&mut self, h: Size, spacing: f32, f: impl FnOnce(&mut Self)) {
        let r = self.alloc(Size::FILL, h);
        self.region(r, Dir::Row, spacing, CrossAlign::Center, f);
    }
    /// A vertical strip of width `w` (taking the rest of the height) whose children flow top to bottom.
    pub fn column(&mut self, w: Size, spacing: f32, f: impl FnOnce(&mut Self)) {
        let r = self.alloc(w, Size::FILL);
        self.region(r, Dir::Column, spacing, CrossAlign::Start, f);
    }
    /// The rest of the current flow, shrunk by `insets`.
    pub fn inset(&mut self, insets: Insets, spacing: f32, f: impl FnOnce(&mut Self)) {
        let r = self.alloc(Size::FILL, Size::FILL).deflate(insets);
        self.region(r, Dir::Column, spacing, CrossAlign::Start, f);
    }
    /// A strip of height `h` cut into slots by `sizes`; `f(ui, i)` fills slot `i` (each is a column flow).
    pub fn slots_row(&mut self, h: Size, sizes: &[Size], spacing: f32, mut f: impl FnMut(&mut Self, usize)) {
        let strip = self.alloc(Size::FILL, h);
        for (i, r) in split(strip, Dir::Row, spacing, sizes).into_iter().enumerate() {
            self.region(r, Dir::Column, 0.0, CrossAlign::Start, |ui| f(ui, i));
        }
    }

    // ---- drawing (thin wrappers, so views never touch the canvas directly) ----
    pub fn canvas(&mut self) -> &mut dyn Canvas {
        self.canvas
    }
    pub fn fill(&mut self, rect: Rect, radius: f32, color: Color) {
        self.canvas.fill_rrect(rect, radius, color);
    }
    pub fn stroke(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        self.canvas.stroke_rrect(rect, radius, width, color);
    }
    pub fn draw_text(&mut self, text: &str, rect: Rect, style: &TextStyle, color: Color, opts: TextOpts) {
        self.canvas.text(text, rect, style, color, opts);
    }
    pub fn glyph(&mut self, glyph: char, rect: Rect, color: Color) {
        let size = self.env.theme.font_icon_size;
        self.canvas.glyph(glyph, rect, size, color);
    }
    pub fn image(&mut self, id: ImageId, rect: Rect) {
        self.canvas.image(id, rect);
    }
    pub fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        self.canvas.line(a, b, width, color);
    }
    pub fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32, width: f32, color: Color) {
        self.canvas.arc(center, radius, start, sweep, width, color);
    }
    pub fn path(&mut self, d: &'static str, rect: Rect, color: Color) {
        self.canvas.path(d, rect, color);
    }
    pub fn measure(&mut self, text: &str, style: &TextStyle) -> Point {
        self.canvas.measure_text(text, style)
    }
    /// Colour dimmed when the current scope is disabled.
    pub fn tint(&self, c: Color) -> Color {
        let t = self.env.theme;
        match t.disabled_text {
            _ if !self.is_disabled() => c,
            Some(gray) if c == t.text || c == t.border || c == t.accent => gray,
            _ => c.mul_alpha(t.disabled_alpha),
        }
    }

    // ---- recording ----
    fn push_a11y(&mut self, mut node: A11yNode) {
        node.parent = self.a11y_parents.last().copied();
        self.a11y.push(node);
    }

    /// Records a hit + accessibility node and returns the widget's state for painting.
    pub fn widget(&mut self, id: WidgetId, rect: Rect, spec: Spec<A>) -> Response {
        let enabled = !self.is_disabled();
        let focusable = spec.focusable && enabled;
        self.push_a11y(A11yNode {
            id,
            parent: None,
            role: spec.role,
            name: spec.name.clone(),
            value: spec.value.clone(),
            rect,
            focusable,
            enabled,
            checked: spec.checked,
            selected: spec.selected,
            expanded: spec.expanded,
            range: spec.range,
            password: spec.password,
        });
        self.hits.push(Hit {
            rect,
            clip: self.clips.last().copied(),
            id,
            action: if enabled { spec.action } else { None },
            role: spec.role,
            name: spec.name,
            value: spec.value,
            focusable,
            enabled,
            cursor: spec.cursor,
            draggable: spec.draggable && enabled,
            scroll: spec.scroll,
            opaque: spec.opaque,
            group: if focusable { self.group } else { None },
            checked: spec.checked,
            selected: spec.selected,
            expanded: spec.expanded,
            range: spec.range,
            tooltip: spec.tooltip,
            focus_as: spec.focus_as,
        });
        let i = self.env.interaction;
        let clicked =
            enabled
                && self.env.events.iter().any(
                    |e| matches!(e, Event::Click { id: cid, button: crate::input::Button::Left, .. } if *cid == id),
                );
        Response {
            id: Some(id),
            rect,
            hovered: i.is_hovered(id),
            pressed: enabled && i.is_pressed(id),
            focused: i.focus() == Some(id),
            focus_visible: i.focus() == Some(id) && i.focus_visible(),
            enabled,
            clicked,
        }
    }

    /// Declares the press light for a pressed or just clicked widget.
    pub fn ripple(&mut self, r: &Response, radius: f32) {
        let Some(id) = r.id.filter(|_| r.enabled) else { return };
        let press = self.env.interaction.press_origin(id).filter(|_| r.pressed);
        let click = || {
            let serial = self.env.interaction.press_serial();
            self.env.events.iter().find_map(|e| match e {
                Event::Click { id: c, pos, .. } if *c == id => Some((*pos, serial)),
                _ => None,
            })
        };
        if let Some((origin, serial)) = press.or_else(click) {
            self.motion(id, r.rect, MotionKind::Ripple { origin, radius, serial });
        }
    }

    pub fn request_focus(&mut self, id: WidgetId) {
        self.focus_request = Some(id);
    }

    pub fn request_popup(&mut self, popup: PopupRequest) {
        self.popups.push(popup);
    }

    /// Everything recorded before this call is out of keyboard reach (modal dialog, menu).
    pub fn modal(&mut self, rect: Rect, name: &str) {
        self.block(rect, name);
        self.modal_from = self.hits.len();
    }

    pub(crate) fn modal_from(&self) -> usize {
        self.modal_from
    }

    pub(crate) fn restore_modal(&mut self, from: usize) {
        self.modal_from = from;
    }

    /// Text carets are normally drawn blinking by the compositor; still renders draw them into the picture.
    pub fn set_static_carets(&mut self, yes: bool) {
        self.static_carets = yes;
    }
    pub fn static_carets(&self) -> bool {
        self.static_carets
    }

    pub fn shadow(&mut self, rect: Rect, radius: f32, shadow: &Shadow) {
        self.canvas.shadow(rect, radius, shadow);
    }

    /// Text fields and closed selects drawn inside use `font`.
    pub fn with_field_font<R>(&mut self, font: TextStyle, f: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.field_font.replace(font);
        let r = f(self);
        self.field_font = outer;
        r
    }

    pub(crate) fn field_font(&self) -> TextStyle {
        self.field_font.unwrap_or_else(|| self.theme().font_body)
    }

    /// Blurs what was drawn before inside `rect` (CSS `backdrop-filter`).
    pub fn blur_behind(&mut self, rect: Rect, sigma: f32) {
        self.canvas.blur_behind(rect, sigma);
    }

    /// An opaque pointer blocker (panel, scrim): hit testing stops here for everything recorded earlier.
    pub fn block(&mut self, rect: Rect, name: &str) {
        let id = self.make_id(name);
        let enabled = !self.is_disabled();
        self.hits.push(Hit {
            rect,
            clip: self.clips.last().copied(),
            id,
            action: None,
            role: Role::Pane,
            name: name.to_string(),
            value: None,
            focusable: false,
            enabled,
            cursor: Cursor::Arrow,
            draggable: false,
            scroll: false,
            opaque: true,
            group: None,
            checked: None,
            selected: false,
            expanded: None,
            range: None,
            tooltip: None,
            focus_as: None,
        });
    }

    /// Accessible-only node (static text, images): no hit.
    pub fn a11y_text(&mut self, id: WidgetId, role: Role, name: &str, rect: Rect) {
        self.a11y_value(id, role, name, None, None, rect);
    }

    /// Accessible-only node with a value (progress, chart).
    pub fn a11y_value(
        &mut self,
        id: WidgetId,
        role: Role,
        name: &str,
        value: Option<String>,
        range: Option<(f32, f32, f32)>,
        rect: Rect,
    ) {
        self.push_a11y(A11yNode {
            id,
            parent: None,
            role,
            name: name.to_string(),
            value,
            rect,
            focusable: false,
            enabled: !self.is_disabled(),
            checked: None,
            selected: false,
            expanded: None,
            range,
            password: false,
        });
    }

    /// Declares something that must move; the compositor runs it between frames.
    pub fn motion(&mut self, id: WidgetId, rect: Rect, kind: MotionKind) {
        self.motions.push(MotionDecl { id, rect, kind });
    }

    pub fn events(&self) -> &'a [Event<A>] {
        self.env.events
    }
    pub fn interaction(&self) -> &'a Interaction {
        self.env.interaction
    }
}

/// The host loop in one place: previous record + input → events → this pass.
pub struct Session<A> {
    pub interaction: Interaction,
    pub tooltip: Tooltip,
    frame: Frame<A>,
}

impl<A: Clone> Default for Session<A> {
    fn default() -> Self {
        Session { interaction: Interaction::new(), tooltip: Tooltip::default(), frame: Frame::default() }
    }
}

impl<A: Clone> Session<A> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn frame(&self) -> &Frame<A> {
        &self.frame
    }
    /// Input stage: runs the state machine against the last record. Cheap; call on every input.
    /// Hover/press/focus changes show up in `interaction.take_changed()` for the scheduler.
    pub fn step(&mut self, input: &Input) -> Vec<Event<A>> {
        let events = self.interaction.step(&self.frame, input);
        if self.tooltip.update(&self.frame, &self.interaction, input) {
            self.interaction.mark_changed();
        }
        events
    }

    /// Paint stage: runs `view` with the events from `step` and stores the new record.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        canvas: &mut dyn Canvas,
        theme: &Theme,
        scale: f32,
        input: &Input,
        events: &[Event<A>],
        bounds: Rect,
        view: impl FnOnce(&mut Ui<'_, A>),
    ) {
        let env = Env { theme, scale, input, interaction: &self.interaction, events };
        self.frame = Ui::run(canvas, env, bounds, view);
        // Focus asked for by the view is taken only when focus is not already inside the current tab stops.
        if let Some(id) = self.frame.focus_request {
            let inside = self.interaction.focus().is_some_and(|f| self.frame.is_focusable(f));
            // A request for a hit behind a modal layer would be cleared and re-taken forever.
            if !inside && self.frame.is_focusable(id) {
                self.interaction.set_focus(Some(id));
            }
        }
    }

    /// Moves keyboard focus, for hosts that give it back to a text input after a click elsewhere.
    pub fn focus(&mut self, id: WidgetId) {
        self.interaction.set_focus(Some(id));
    }

    /// `step` + `paint` in one call. Returns the events the host should dispatch (clicks carry the action).
    pub fn run(
        &mut self,
        canvas: &mut dyn Canvas,
        theme: &Theme,
        scale: f32,
        input: &Input,
        bounds: Rect,
        view: impl FnOnce(&mut Ui<'_, A>),
    ) -> Vec<Event<A>> {
        let events = self.step(input);
        self.paint(canvas, theme, scale, input, &events, bounds, view);
        events
    }
}
