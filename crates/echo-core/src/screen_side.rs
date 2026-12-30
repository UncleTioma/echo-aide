//! What one screen shows of the bar and where the bar strip sits.
//! Pure functions and one small timing state; the platform supplies the facts.

/// Half-open pixel rectangle `[left, right) x [top, bottom)`; may have negative origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        !self.is_empty()
            && !o.is_empty()
            && self.left < o.right
            && o.left < self.right
            && self.top < o.bottom
            && o.top < self.bottom
    }
    pub fn covers(&self, o: &Rect) -> bool {
        self.left <= o.left && self.top <= o.top && self.right >= o.right && self.bottom >= o.bottom
    }
    /// Euclidean distance in pixels from a point to the rectangle (0 inside).
    pub fn distance_to(&self, x: i32, y: i32) -> f64 {
        let dx = (self.left - x).max(0).max(x - (self.right - 1).max(self.left)) as f64;
        let dy = (self.top - y).max(0).max(y - (self.bottom - 1).max(self.top)) as f64;
        dx.hypot(dy)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dock {
    Bottom,
    Top,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// Margin kept at both ends of the long axis, in DIP (Echo 0.50).
pub const MARGIN_DIP: i32 = 8;
pub const MIN_LENGTH_PCT: u32 = 30;
pub const SNAP_POINTS: [u32; 3] = [50, 75, 100];
pub const SNAP_TOLERANCE_PCT: f64 = 3.0;
/// Pointer must dwell on the edge thread this long before the bar comes out.
pub const REVEAL_DELAY_MS: u32 = 30;
/// The bar goes away when the pointer is farther than this from it.
pub const LEAVE_DISTANCE_PX: f64 = 80.0;
/// Height of the invisible edge thread, in DIP.
pub const THREAD_DIP: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StripSpec {
    pub dock: Dock,
    /// 30..=100, clamped.
    pub length_pct: u32,
    pub align: Align,
    pub thickness_dip: i32,
    pub dpi: u32,
}

fn scale(v: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi } as i64;
    ((v as i64 * dpi + 48) / 96) as i32
}

/// Snaps a dragged length to 50/75/100 % when within 3 %, then clamps to 30..=100.
pub fn snap_length(pct: f64) -> u32 {
    let pct = if pct.is_finite() { pct } else { 100.0 };
    for p in SNAP_POINTS {
        if (pct - f64::from(p)).abs() <= SNAP_TOLERANCE_PCT {
            return p;
        }
    }
    (pct.round() as i64).clamp(i64::from(MIN_LENGTH_PCT), 100) as u32
}

/// The bar strip on `area` (monitor work area, physical pixels). The strip is flush with
/// the docked edge; along the long axis it keeps an 8 DIP margin, is shortened to
/// `length_pct` of what is left and placed by `align`. Odd leftovers go to the far side.
pub fn bar_strip(area: Rect, spec: StripSpec) -> Rect {
    let horizontal = matches!(spec.dock, Dock::Bottom | Dock::Top);
    let (lo, hi, short) =
        if horizontal { (area.left, area.right, area.height()) } else { (area.top, area.bottom, area.width()) };
    let margin = scale(MARGIN_DIP, spec.dpi);
    let avail = (hi - lo - 2 * margin).max(0);
    let pct = spec.length_pct.clamp(MIN_LENGTH_PCT, 100) as i64;
    let len = ((i64::from(avail) * pct + 50) / 100) as i32;
    let removed = avail - len;
    let before = match spec.align {
        Align::Start => 0,
        Align::Center => removed / 2,
        Align::End => removed,
    };
    let start = lo + margin + before.min(avail);
    let end = start + len;
    let thick = scale(spec.thickness_dip, spec.dpi).clamp(0, short.max(0));
    match spec.dock {
        Dock::Bottom => Rect::new(start, area.bottom - thick, end, area.bottom),
        Dock::Top => Rect::new(start, area.top, end, area.top + thick),
        Dock::Left => Rect::new(area.left, start, area.left + thick, end),
        Dock::Right => Rect::new(area.right - thick, start, area.right, end),
    }
}

/// The 2 DIP edge thread along the monitor edge, only as long as the bar itself.
pub fn edge_thread(monitor: Rect, bar: Rect, dock: Dock, dpi: u32) -> Rect {
    let t = scale(THREAD_DIP, dpi).max(1);
    match dock {
        Dock::Bottom => Rect::new(bar.left, monitor.bottom - t, bar.right, monitor.bottom),
        Dock::Top => Rect::new(bar.left, monitor.top, bar.right, monitor.top + t),
        Dock::Left => Rect::new(monitor.left, bar.top, monitor.left + t, bar.bottom),
        Dock::Right => Rect::new(monitor.right - t, bar.top, monitor.right, bar.bottom),
    }
}

/// A window "touches" the bar when it overlaps the strip (a maximised window ends at
/// the reserved strip and does not; a window dragged over it does).
pub fn window_touches_strip(window: Rect, strip: Rect) -> bool {
    window.intersects(&strip)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowKind {
    None,
    Normal,
    /// Maximised ordinary window: NOT fullscreen.
    Maximised,
    /// Game, video or F11 browser: owns the whole monitor.
    Fullscreen,
}

pub const QUNS_RUNNING_D3D_FULLSCREEN: i32 = 3;
pub const QUNS_PRESENTATION_MODE: i32 = 4;

/// Classifies the foreground window of one monitor. `is_shell` is true for the desktop,
/// taskbar and our own windows. `notification_state` is `SHQueryUserNotificationState`.
pub fn classify_window(
    rect: Rect,
    monitor: Rect,
    zoomed: bool,
    has_caption: bool,
    is_shell: bool,
    notification_state: i32,
) -> WindowKind {
    if is_shell || rect.is_empty() || monitor.is_empty() {
        return WindowKind::None;
    }
    if !rect.intersects(&monitor) {
        return WindowKind::None;
    }
    if notification_state == QUNS_RUNNING_D3D_FULLSCREEN || notification_state == QUNS_PRESENTATION_MODE {
        return WindowKind::Fullscreen;
    }
    if rect.covers(&monitor) && !(zoomed && has_caption) {
        return WindowKind::Fullscreen;
    }
    if zoomed {
        WindowKind::Maximised
    } else {
        WindowKind::Normal
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoHide {
    Off,
    Always,
    WhenWindowTouches,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Full,
    PillOnly,
    PanelOnly,
    Nothing,
}

#[derive(Clone, Copy, Debug)]
pub struct SideInput {
    pub window: WindowKind,
    pub auto_hide: AutoHide,
    /// A window overlaps the bar strip.
    pub window_touches_bar: bool,
    /// Edge reveal state (see [`EdgeReveal`]).
    pub revealed: bool,
    /// A panel or menu is open.
    pub open: bool,
    /// The pill has something urgent (timer end, recording, notification).
    pub urgent: bool,
}

/// What this screen shows. Over a fullscreen window the bar never comes out by pointer;
/// only an open panel (user's own action) or an urgent pill gets through, the panel
/// first. With the bar hidden by auto-hide the same two rules apply.
pub fn screen_side(i: &SideInput) -> Side {
    let hidden = match i.window {
        WindowKind::Fullscreen => true,
        _ => match i.auto_hide {
            AutoHide::Off => false,
            AutoHide::Always => !i.revealed,
            AutoHide::WhenWindowTouches => i.window_touches_bar && !i.revealed,
        },
    };
    if !hidden {
        return Side::Full;
    }
    if i.open {
        Side::PanelOnly
    } else if i.urgent {
        Side::PillOnly
    } else {
        Side::Nothing
    }
}

/// Pointer-at-the-edge reveal with a dwell delay and a leave distance.
#[derive(Clone, Copy, Debug, Default)]
pub struct EdgeReveal {
    revealed: bool,
    entered_at: Option<u32>,
}

impl EdgeReveal {
    pub fn revealed(&self) -> bool {
        self.revealed
    }

    /// Feed on every pointer poll. `hold` keeps the bar (panel open, input focused).
    /// `suppress` (fullscreen) resets everything.
    pub fn update(
        &mut self,
        now_ms: u32,
        pointer: (i32, i32),
        thread: Rect,
        bar: Rect,
        hold: bool,
        suppress: bool,
    ) -> bool {
        let (x, y) = pointer;
        if suppress {
            *self = Self::default();
            return false;
        }
        let on_thread = thread.contains(x, y);
        if self.revealed {
            if on_thread || hold || bar.distance_to(x, y) <= LEAVE_DISTANCE_PX {
                return true;
            }
            *self = Self::default();
            return false;
        }
        if !on_thread {
            self.entered_at = None;
            return false;
        }
        let t0 = *self.entered_at.get_or_insert(now_ms);
        if now_ms.wrapping_sub(t0) >= REVEAL_DELAY_MS {
            self.revealed = true;
            self.entered_at = None;
        }
        self.revealed
    }

    /// When a poll is needed even if the pointer does not move (dwell on the thread).
    pub fn next_deadline_ms(&self) -> Option<u32> {
        self.entered_at.map(|t| t.wrapping_add(REVEAL_DELAY_MS))
    }
}
