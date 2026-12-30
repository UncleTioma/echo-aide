//! What a pass records: hits, focus order, motions, accessibility nodes.

use crate::geom::{Point, Rect};
use crate::ids::WidgetId;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Button,
    Switch,
    CheckBox,
    Radio,
    Text,
    Link,
    Group,
    List,
    ListItem,
    Slider,
    Edit,
    Tab,
    Pane,
    Image,
    ProgressBar,
    Menu,
    MenuItem,
    ComboBox,
    Dialog,
    ToolTip,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    IBeam,
    ResizeH,
    ResizeV,
    Move,
    NotAllowed,
}

#[derive(Clone, Debug)]
pub struct Hit<A> {
    pub rect: Rect,
    /// Intersection of all clips active when recorded; the pointer must be inside it too.
    pub clip: Option<Rect>,
    pub id: WidgetId,
    pub action: Option<A>,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub focusable: bool,
    pub enabled: bool,
    pub cursor: Cursor,
    pub draggable: bool,
    /// Receives wheel events.
    pub scroll: bool,
    /// Swallows pointer input for everything below it (panels, modal scrims).
    pub opaque: bool,
    /// Arrow keys move focus among focusable hits of the same group.
    pub group: Option<WidgetId>,
    pub checked: Option<bool>,
    pub selected: bool,
    /// Expand/collapse state (select, submenu).
    pub expanded: Option<bool>,
    /// `(min, max, now)` for range controls.
    pub range: Option<(f32, f32, f32)>,
    /// Shown by the session after a hover delay.
    pub tooltip: Option<String>,
    /// A press moves focus here instead (rows of a list keep focus on the list).
    pub focus_as: Option<WidgetId>,
}

impl<A> Hit<A> {
    pub fn contains(&self, p: Point) -> bool {
        self.rect.contains(p) && self.clip.is_none_or(|c| c.contains(p))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MotionKind {
    /// `None` = indeterminate.
    Progress {
        value: Option<f32>,
    },
    CaretBlink,
    /// Voice level wave.
    Wave,
    /// Running text: content wider than the viewport.
    Marquee {
        content_width: f32,
    },
    /// Light spreading from the press point, clipped to the declared rect. One shot per `serial`.
    Ripple {
        origin: Point,
        radius: f32,
        serial: u32,
    },
    /// A fling is running: the host keeps ticking frames until it is gone.
    Scroll {
        velocity: f32,
    },
}

/// Something that must move; the compositor runs it, the view does not repaint per frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MotionDecl {
    pub id: WidgetId,
    pub rect: Rect,
    pub kind: MotionKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct A11yNode {
    pub id: WidgetId,
    pub parent: Option<WidgetId>,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub rect: Rect,
    pub focusable: bool,
    pub enabled: bool,
    pub checked: Option<bool>,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub range: Option<(f32, f32, f32)>,
    /// A password field: its value never reaches a screen reader.
    pub password: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PopupKind {
    Select,
    Menu,
}

/// A surface the host must place next to `anchor` (outside this surface if needed).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PopupRequest {
    pub id: WidgetId,
    pub kind: PopupKind,
    pub anchor: Rect,
    /// Wanted width and height.
    pub size: Point,
}

#[derive(Clone, Debug)]
pub struct Frame<A> {
    pub bounds: Rect,
    pub hits: Vec<Hit<A>>,
    /// Focusable, enabled hits in record order.
    pub focus_order: Vec<WidgetId>,
    pub motions: Vec<MotionDecl>,
    pub a11y_nodes: Vec<A11yNode>,
    pub popups: Vec<PopupRequest>,
    /// The view wants focus here (dialog opened, popup search field).
    pub focus_request: Option<WidgetId>,
}

impl<A> Default for Frame<A> {
    fn default() -> Self {
        Frame {
            bounds: Rect::default(),
            hits: Vec::new(),
            focus_order: Vec::new(),
            motions: Vec::new(),
            a11y_nodes: Vec::new(),
            popups: Vec::new(),
            focus_request: None,
        }
    }
}

impl<A> Frame<A> {
    /// Topmost hit under `p` (the last recorded one wins), clips respected.
    pub fn hit_test(&self, p: Point) -> Option<&Hit<A>> {
        self.hits.iter().rev().find(|h| h.contains(p))
    }
    pub fn hit(&self, id: WidgetId) -> Option<&Hit<A>> {
        self.hits.iter().find(|h| h.id == id)
    }
    pub fn is_focusable(&self, id: WidgetId) -> bool {
        self.focus_order.contains(&id)
    }
    /// Nothing animates: the host may stop its tick timer. A ripple is the compositor's business alone.
    pub fn is_static(&self) -> bool {
        self.motions.iter().all(|m| matches!(m.kind, MotionKind::Ripple { .. }))
    }
}
