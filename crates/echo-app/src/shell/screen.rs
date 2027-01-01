//! One monitor: the window pair, the app bar and the islands (bar card, panel).

use std::time::{Duration, Instant};

use echo_core::bar_edit::{
    edit::{self, Drop, EditMsg},
    place::{self, AppSlot, Part},
    release::{self, Release},
    wheel::{self, WheelGesture},
};
use echo_core::bar_focus::{popup_closes, FocusLoss, Front, Hold, Raise};
use echo_core::bar_mode::{area_with_strip, input_region, thickness_px, BarMode, Phase, Visibility};
use echo_core::screen_side::Align;
use echo_core::screen_side::{
    bar_strip, edge_thread, screen_side, AutoHide, Dock, EdgeReveal, Rect, Side, SideInput, StripSpec, WindowKind,
};
use echo_gfx::windows::core::{Interface, Result, HSTRING};
use echo_gfx::windows::Foundation::TimeSpan;
use echo_gfx::windows::UI::Composition::{CompositionBrush, SpriteVisual, Visual};
use echo_gfx::{Gfx, Surface, WindowTarget};
use echo_motion::bar::{BarMotion, BarMotionPrefs};
use echo_platform::appbar::AppBar;
use echo_platform::monitors::Monitor;
use echo_platform::overlay::Overlay;
use echo_platform::uiloop::{MouseButton, MouseKind};
use echo_platform::{info, warn};
use echo_ui::{Button, Event, Hit, ImageId, Input, Key, KeyPress, Mods, Point, Session, Theme, Topics, Ui};
use windows_numerics::{Vector2, Vector3};

use super::actions_view::ActionMsg;
use super::app_buttons::{popup_button, AppPointer};
use super::bar_slide::{self, SLIDE};
use super::canvas::MeasuredCanvas;
use super::clip::{
    flight::Flight,
    pill::{BarCard, CardMsg},
};
use super::config::BarConfig;
use super::damage::Drawn;
use super::geometry::{self, px};
use super::motion_layers::{self, BarLayers};
use super::page_layer::{self, PageLayer, PagerLook};
use super::perf;
use super::popups::{tooltip::Bubble, PlayerMsg};
use super::scroll_layer::{self, ScrollLayer};
use super::view::{self, BarData, Msg, PanelKind};
use echo_core::bar_actions::{seek_drag, MediaCommand, SeekInput, SeekLine, SeekStep};
use echo_core::bar_apps::{self, HoverChange, Over};
use echo_core::bar_menu::MenuOf;
use echo_core::bar_tooltip;

pub const CLOCK: Topics = Topics::bit(0);
pub const PANEL: Topics = Topics::bit(1);
pub const LAYOUT: Topics = Topics::bit(2);
pub const DATA: Topics = Topics::bit(5);
pub const NOTIF: Topics = Topics::bit(6);
pub(crate) const BAR_INPUT: Topics = Topics::bit(3);
pub(crate) const PANEL_INPUT: Topics = Topics::bit(4);
pub(crate) const NOTIF_INPUT: Topics = Topics::bit(7);

const THICKNESS_DIP: i32 = 64;
const CARD_INSET_DIP: i32 = 0;
/// Corner radius of the bar and of the popup.
const BAR_RADIUS: f32 = 12.0;
const PANEL_RADIUS: f32 = 16.0;
const PANEL_SIZE_DIP: (i32, i32) = (320, 262);
const PANEL_GAP_DIP: i32 = 8;
/// An auto-hiding bar leaving or coming back to its edge.
const BAR_SLIDE_MS: u32 = 180;
/// Pointer poll while a revealed bar waits for the pointer to move away.
const LEAVE_POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandKind {
    Bar,
    Panel,
    Notif,
}

impl IslandKind {
    pub fn topics(self) -> Topics {
        match self {
            IslandKind::Bar => CLOCK | PANEL | LAYOUT | DATA | BAR_INPUT,
            IslandKind::Panel => PANEL | LAYOUT | DATA | CLOCK | PANEL_INPUT,
            IslandKind::Notif => DATA | LAYOUT | NOTIF | NOTIF_INPUT,
        }
    }

    fn input_topic(self) -> Topics {
        match self {
            IslandKind::Bar => BAR_INPUT,
            IslandKind::Panel => PANEL_INPUT,
            IslandKind::Notif => NOTIF_INPUT,
        }
    }
}

/// What painting reads (and, for interactive popups, updates) besides the screen itself.
pub struct Context<'a> {
    pub gfx: &'a Gfx,
    pub theme: &'a Theme,
    pub data: &'a mut BarData,
}

/// One rounded surface with its own record; coordinates inside are logical and local.
struct Island {
    kind: IslandKind,
    visual: SpriteVisual,
    glass: echo_gfx::Glass,
    surface: Option<Surface>,
    drawn: Drawn,
    session: Session<Msg>,
    pending_input: Input,
    pending_events: Vec<Event<Msg>>,
    /// Monitor-local pixels.
    rect: Rect,
    shown: bool,
    pointer_inside: bool,
    /// What the view is painted with; only the gallery reads it (tooltips).
    hover: Option<Point>,
    /// The layers are replaced by the pictures of a screen slide.
    sliding: bool,
    /// The bar's moving parts; the panel is one picture.
    layers: Option<BarLayers>,
    vertical: bool,
    /// The panel holds a long list that scrolls as a layer.
    scrolls: bool,
    scroller: Option<ScrollLayer>,
    /// The panel is the quick one, whose pages slide as a layer.
    pages: bool,
    pager: Option<PageLayer>,
    /// Drawn or moved since screen readers were last told.
    repainted: bool,
    pending_land: Option<ImageId>,
}

impl Island {
    fn new(
        gfx: &Gfx,
        kind: IslandKind,
        parent: &echo_gfx::windows::UI::Composition::ContainerVisual,
        theme: &Theme,
        scale: f32,
    ) -> Result<Island> {
        // The bar is one opaque strip, as the old one was.
        let (tint, radius) = match kind {
            IslandKind::Bar => (1.0, BAR_RADIUS),
            IslandKind::Panel | IslandKind::Notif => (0.55, PANEL_RADIUS),
        };
        let style = super::look::glass_style(theme, tint);
        let glass =
            echo_gfx::Glass::new(gfx, parent, style, echo_gfx::Rect::new(0.0, 0.0, 1.0, 1.0), radius * scale, scale)?;
        let visual = gfx.compositor().CreateSpriteVisual()?;
        glass.content().Children()?.InsertAtTop(&visual)?;
        visual.cast::<Visual>()?.SetIsVisible(false)?;
        Ok(Island {
            kind,
            visual,
            glass,
            surface: None,
            drawn: Drawn::default(),
            session: Session::new(),
            pending_input: Input::default(),
            pending_events: Vec::new(),
            rect: Rect::default(),
            shown: false,
            pointer_inside: false,
            hover: None,
            sliding: false,
            layers: match kind {
                IslandKind::Bar => Some(BarLayers::new(gfx)?),
                IslandKind::Panel | IslandKind::Notif => None,
            },
            vertical: false,
            scrolls: false,
            scroller: None,
            pages: false,
            pager: None,
            repainted: false,
            pending_land: None,
        })
    }

    fn place(&mut self, rect: Rect, shown: bool, radius: f32) -> Result<()> {
        self.repainted |= self.rect != rect || self.shown != shown;
        self.rect = rect;
        self.shown = shown;
        if !shown {
            self.drop_scroller()?;
            self.drop_pager()?;
        }
        self.glass.put(
            echo_gfx::Rect::new(rect.left as f32, rect.top as f32, rect.width() as f32, rect.height() as f32),
            radius * self.glass.scale(),
        )?;
        self.visual.cast::<Visual>()?.SetIsVisible(shown)?;
        self.glass.visual().cast::<Visual>()?.SetIsVisible(shown)
    }

    fn drop_scroller(&mut self) -> Result<()> {
        if self.scroller.take().is_some() {
            self.visual.Children()?.RemoveAll()?;
        }
        Ok(())
    }

    /// Frees the picture of a closed panel; reopening it paints it again. True if there was one.
    fn release(&mut self) -> Result<bool> {
        if self.surface.take().is_none() {
            return Ok(false);
        }
        self.drawn.clear();
        // The brush would keep the surface alive.
        self.visual.SetBrush(None::<&CompositionBrush>)?;
        Ok(true)
    }

    fn drop_pager(&mut self) -> Result<()> {
        if self.pager.take().is_some() {
            self.visual.Children()?.RemoveAll()?;
        }
        Ok(())
    }

    /// Runs the view and draws only if the picture differs from the one on screen.
    fn paint(
        &mut self,
        cx: &mut Context<'_>,
        scale: f32,
        mut view: impl FnMut(&mut Ui<'_, Msg>, &mut BarData) -> bool,
    ) -> Result<()> {
        if !self.shown || self.rect.is_empty() {
            return Ok(());
        }
        let (w, h) = (self.rect.width() as f32 / scale, self.rect.height() as f32 / scale);
        let mut frame = perf::Frame::start(match self.kind {
            IslandKind::Bar => "bar",
            IslandKind::Panel => "panel",
            IslandKind::Notif => "notif",
        });
        // Widths come from DirectWrite: an estimate clips what is laid out by them.
        let mut canvas = MeasuredCanvas::new(cx.gfx);
        let bounds = echo_ui::Rect::new(0.0, 0.0, w, h);
        let mut input = std::mem::take(&mut self.pending_input);
        if input.pointer.is_none() {
            input.pointer = self.hover;
        }
        let events = std::mem::take(&mut self.pending_events);
        let mut again = false;
        self.session.paint(&mut canvas, cx.theme, scale, &input, &events, bounds, |ui| {
            again = view(ui, cx.data);
        });
        if again {
            canvas = MeasuredCanvas::new(cx.gfx);
            let follow = self.session.step(&Input::default());
            self.session.paint(&mut canvas, cx.theme, scale, &Input::default(), &follow, bounds, |ui| {
                let _ = view(ui, cx.data);
            });
        }
        self.repainted = true;
        if let Some(f) = &mut frame {
            f.lap("record");
            f.add(format_args!("again={again} ops={}", canvas.rec.ops.len()));
        }
        let size = echo_gfx::metrics::surface_px(w, h, scale);
        let resized = self.surface.as_ref().is_none_or(|s| s.size_px() != size || s.is_stale(cx.gfx));
        if std::mem::take(&mut self.sliding) {
            self.visual.Children()?.RemoveAll()?;
            if let Some(layers) = &mut self.layers {
                *layers = BarLayers::new(cx.gfx)?;
            }
        }
        let mut canvas = canvas.rec;
        // A long list moves as a layer of its own.
        let spec = self.scrolls.then(|| super::gallery_view::scroll_spec(cx.data, bounds, cx.theme)).flatten();
        let list = spec.and_then(|spec| scroll_layer::split(&canvas.ops, &spec).map(|s| (spec, s)));
        let list = list.map(|(spec, s)| {
            canvas.ops = s.base;
            (spec, (s.content, s.over))
        });
        // So do the pages of the quick panel.
        let spec = self.pages.then(|| super::quick_view::pager_spec(&cx.data.quick, bounds)).flatten();
        let pages = spec.and_then(|spec| page_layer::split(&canvas.ops, &spec, scale).map(|s| (spec, s)));
        let pages = pages.map(|(spec, (base, content))| {
            canvas.ops = base;
            let hovered = self.session.interaction.hovered().and_then(|id| self.session.frame().hit(id));
            let hover = hovered.and_then(|h| h.action.as_ref()).and_then(super::quick_view::dot_page);
            let look = PagerLook { hover, accent: cx.theme.accent, track: cx.theme.track, dim: cx.theme.text_dim };
            (spec, look, content)
        });
        // App and shortcut icons become layers of their own on the bar.
        let bell_rect = self.layers.as_ref().and_then(|_| {
            self.session
                .frame()
                .hits
                .iter()
                .find(|h| h.action == Some(Msg::Open(PanelKind::Notifications)))
                .map(|h| echo_ui::Rect::new(h.rect.center().x - 12.0, h.rect.center().y - 12.0, 24.0, 24.0))
        });
        let (ops, icons, bell) = match &self.layers {
            Some(_) => {
                let data = &*cx.data;
                let preview = data.app_drop.as_ref().and_then(|d| d.icon);
                let (ops, icons) = motion_layers::split_icons(&canvas.ops, |id| {
                    preview == Some(id)
                        || data.apps.iter().any(|a| a.icon == Some(id))
                        || data.actions.shortcuts.iter().any(|s| s.1 == Some(id))
                });
                let (ops, bell) = motion_layers::split_bell(&ops, bell_rect);
                (ops, icons, bell)
            }
            None => (canvas.ops, Vec::new(), None),
        };
        if resized {
            let surface = Surface::new(cx.gfx, w, h, scale)?;
            if self.layers.is_none() {
                self.visual.SetBrush(&surface.brush(cx.gfx)?)?;
            }
            self.visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            self.surface = Some(surface);
            // The layers hold brushes of the old surface.
            if let Some(layers) = &mut self.layers {
                *layers = BarLayers::new(cx.gfx)?;
            }
        }
        if let Some(surface) = &mut self.surface {
            let painted = self.drawn.paint(cx.gfx, surface, (w, h), ops, &cx.data.images, resized)?;
            if let Some(f) = &mut frame {
                f.lap("paint");
                f.add(format_args!("surface={painted} resized={resized}"));
            }
        }
        let faded = cx.data.app_drop.as_ref().and_then(|d| match d.slot {
            AppSlot::Insert(_) => d.icon,
            AppSlot::Move { from, .. } => cx.data.apps.get(from).and_then(|a| a.icon),
        });
        let land = self.pending_land.take();
        if let (Some(layers), Some(surface)) = (&mut self.layers, &self.surface) {
            layers.set_app_drag(faded, land);
            let motion = cx.data.actions.motion.resolve(echo_gfx::motion_prefs().reduced);
            let islands = motion_layers::islands(&self.drawn.ops, (w, h), self.vertical);
            let look = (motion, scale, self.vertical);
            layers.sync(cx.gfx, &self.visual, surface, &islands, &icons, bell, &cx.data.images, look)?;
        }
        if pages.is_none() {
            self.drop_pager()?;
        }
        match list {
            Some((spec, parts)) => {
                let layer = match self.scroller.take() {
                    Some(layer) => layer,
                    None => ScrollLayer::new(cx.gfx, &self.visual)?,
                };
                self.scroller.insert(layer).sync(cx.gfx, spec, parts, (w, h), scale, &cx.data.images)?;
            }
            None => self.drop_scroller()?,
        }
        if let Some((spec, look, content)) = pages {
            let layer = match self.pager.take() {
                Some(layer) => layer,
                None => PageLayer::new(cx.gfx, &self.visual, spec.page)?,
            };
            self.pager.insert(layer).sync(cx.gfx, spec, look, content, scale, &cx.data.images)?;
        }
        if let Some(f) = &mut frame {
            f.lap("layers");
        }
        Ok(())
    }

    /// Paints each screen on the way once and hands the movement to the compositor.
    fn slide(
        &mut self,
        cx: &Context<'_>,
        scale: f32,
        (from, to): (f32, usize),
        mut view: impl FnMut(&mut Ui<'_, Msg>, f32),
    ) -> Result<()> {
        let (w, h) = (self.rect.width() as f32 / scale, self.rect.height() as f32 / scale);
        let bounds = echo_ui::Rect::new(0.0, 0.0, w, h);
        // The destination comes last, so that its hit regions are the ones that stay.
        let pages: Vec<_> = bar_slide::passed(from, to)
            .into_iter()
            .map(|page| {
                let mut canvas = MeasuredCanvas::new(cx.gfx);
                let input = Input::default();
                self.session.paint(&mut canvas, cx.theme, scale, &input, &[], bounds, |ui| view(ui, page as f32));
                (page, canvas.rec.ops)
            })
            .collect();
        let insets = super::bar_layout_view::insets(cx.data.edit.is_some());
        let layout = bar_slide::Layout { size: (w, h), scale, vertical: self.vertical, insets };
        self.sliding = true;
        bar_slide::start(cx.gfx, &self.visual, &layout, pages, &cx.data.images, (from, to))
    }

    /// Feeds one pointer snapshot; returns the actions of completed left clicks.
    fn input(&mut self, input: &Input, changed: &mut Topics) -> Vec<Msg> {
        let events = self.session.step(input);
        if self.kind == IslandKind::Panel {
            if input.pointer.is_some() {
                self.pending_input.pointer = input.pointer;
            }
            if input.wheel != Point::default() {
                self.pending_input.wheel.x += input.wheel.x;
                self.pending_input.wheel.y += input.wheel.y;
                *changed |= self.kind.input_topic();
            }
            if input.pressed(Button::Left) {
                self.pending_input = std::mem::take(&mut self.pending_input).press(Button::Left);
            }
            if input.is_down(Button::Left) {
                self.pending_input = std::mem::take(&mut self.pending_input).hold(Button::Left);
            }
            if input.released(Button::Left) {
                self.pending_input = std::mem::take(&mut self.pending_input).release(Button::Left);
            }
            self.pending_input.time_ms = input.time_ms;
            if !events.is_empty() {
                *changed |= self.kind.input_topic();
            }
            self.pending_events.extend(events.iter().cloned());
        }
        if !self.session.interaction.take_changed().is_empty() {
            *changed |= self.kind.input_topic();
        }
        events
            .into_iter()
            .filter_map(|e| match e {
                Event::Click { action, button: Button::Left, .. } => action,
                // The only thing on the bar that is dragged this way: the newest copy.
                Event::DragStart { id, .. } if self.kind == IslandKind::Bar => {
                    let card = self.session.frame().hit(id).is_some_and(|h| matches!(h.action, Some(Msg::Card(_))));
                    card.then_some(Msg::Card(CardMsg::Drag))
                }
                _ => None,
            })
            .collect()
    }
}

pub struct Screen {
    // Drop order: app bar first (it names the input window), windows last.
    appbar: Option<AppBar>,
    bar: Island,
    notif: super::pill_notif::NotifIsland,
    panel: Island,
    wiggle_bell_due: bool,
    /// Whether screen readers are behind what is drawn.
    a11y: echo_core::a11y_gate::Gate,
    _target: WindowTarget,
    overlay: Overlay,
    monitor: Monitor,
    config: BarConfig,
    /// Work area before we reserved anything: where the strip goes until Explorer answers.
    first_work: Rect,
    granted: Option<Rect>,
    panel_open: bool,
    panel_kind: PanelKind,
    radio_page: Option<super::quick_view::View>,
    weather_forecast: echo_core::weather::Forecast,
    menu_anchor: Option<(i32, i32)>,
    /// The music widget, bar DIPs.
    music_at: Option<echo_ui::Rect>,
    /// An update waits: the bar's menu starts with it.
    update: bool,
    apps: AppPointer,
    pinned_count: usize,
    resting_pinned_slots: Vec<(usize, f32, f32)>,
    pinned_span: Option<(f32, f32)>,
    suppress_menu_up: bool,
    escape_captured: bool,
    outside_captured: bool,
    /// Whether an auto-hiding bar is in, out or on its way.
    visibility: Visibility,
    /// The pill, voice mode or the chat keep it there.
    held_up: bool,
    /// A tray program's menu was opened from the tray popup.
    tray_menu: bool,
    /// Size of an app popup; other panels have fixed ones.
    popup_dip: (i32, i32),
    actions: Vec<Msg>,
    editing: bool,
    press: Option<Press>,
    /// A progress line being dragged, monitor px.
    seek: Option<SeekLine>,
    wheel: WheelGesture,
    /// The hover tooltip and where the pointer last was over our windows.
    tip: Bubble,
    /// A copy on its way to the pill.
    flight: Option<Flight>,
    pointer_at: (i32, i32),
    slide: Option<Slide>,
    /// A drag resting at an end of the bar: which way it turns, and when next.
    edge: Option<(i8, Instant)>,
    scroll: f64,
    max_scroll: f32,
    page: usize,
    page_count: usize,
    /// The bar just came on screen: its islands travel in after the next paint.
    intro: bool,
    /// Numbers of the bar's motion, as last painted.
    motion: BarMotion,
    /// The program being started from the bar, hopping until its window shows.
    launching: Option<(String, std::time::Instant)>,
    appearance: echo_gfx::Appearance,
    fullscreen: bool,
    /// The shell's last fullscreen notice, and the window it was accepted for.
    fullscreen_notice: bool,
    fullscreen_window: u64,
    reveal: EdgeReveal,
    pointer_on_window: bool,
    /// Buttons held, as last reported.
    held: bool,
    captured: Option<IslandKind>,
    side: Side,
    /// Monitor-local edge thread, empty unless auto-hiding.
    thread: Rect,
    region: Vec<Rect>,
    /// A closed panel's picture was freed and the drawing caches are due for a trim.
    released: bool,
}

/// The pointer held down in edit mode.
struct Press {
    what: Held,
    /// Screen pixels along the bar: the bar itself moves while being resized.
    start: i32,
    origin: (f32, f32),
    moved: bool,
    /// What a release would do, as last told.
    aim: Option<Release>,
    /// Where in the widget it was caught, and its width, DIPs.
    grab: (f32, f32),
    /// Bar length in DIPs and percent when the press began.
    length: (f32, u32),
}

enum Held {
    Widget(String),
    Gallery(String, String),
    /// A whole group, by the members it shows.
    Group(Vec<String>),
    /// A length handle; true at the far end.
    Handle(bool),
}

/// Pointer travel that turns a click into a drag, DIPs.
const DRAG_SLOP: f32 = 6.0;
const EDGE_PAUSE: Duration = Duration::from_millis(500);
const FRAME: Duration = Duration::from_millis(16);

/// A screen change in motion.
#[derive(Clone, Copy)]
struct Slide {
    /// Where it started, in screens.
    from: f32,
    /// When the compositor began moving the pictures; `None` until they are painted.
    since: Option<Instant>,
}

fn local(r: Rect, origin: Rect) -> Rect {
    Rect::new(r.left - origin.left, r.top - origin.top, r.right - origin.left, r.bottom - origin.top)
}

impl Screen {
    pub fn new(gfx: &Gfx, monitor: Monitor, config: &BarConfig, theme: &Theme) -> Result<Screen> {
        let overlay = Overlay::create(monitor.rect)?;
        let target = WindowTarget::new(gfx, overlay.show_window(), true)?;
        let scale = echo_gfx::metrics::dpi_scale(monitor.dpi);
        let appearance =
            echo_gfx::Appearance::new(|| echo_platform::uiloop::post(echo_platform::uiloop::Event::SystemChanged))?;
        echo_gfx::enable_host_backdrop(overlay.show_window())?;
        let mut bar = Island::new(gfx, IslandKind::Bar, target.root(), theme, scale)?;
        let mut notif = super::pill_notif::NotifIsland::new(gfx, target.root(), theme, scale)?;
        let mut panel = Island::new(gfx, IslandKind::Panel, target.root(), theme, scale)?;
        bar.glass.set_transparency(appearance.transparency_enabled())?;
        notif.set_transparency(appearance.transparency_enabled())?;
        panel.glass.set_transparency(appearance.transparency_enabled())?;
        let appbar = if config.register {
            match AppBar::start(overlay.input_window()) {
                Ok(a) => Some(a),
                Err(e) => {
                    warn!("appbar: cannot start: {e}");
                    None
                }
            }
        } else {
            None
        };
        bar.vertical = matches!(config.dock, Dock::Left | Dock::Right);
        let screen = Screen {
            appbar,
            bar,
            notif,
            panel,
            wiggle_bell_due: false,
            a11y: Default::default(),
            _target: target,
            overlay,
            monitor,
            config: *config,
            first_work: monitor.work,
            granted: None,
            panel_open: false,
            panel_kind: PanelKind::Calendar,
            radio_page: None,
            weather_forecast: echo_core::weather::Forecast::Now,
            menu_anchor: None,
            music_at: None,
            update: false,
            apps: AppPointer::default(),
            pinned_count: 0,
            resting_pinned_slots: Vec::new(),
            pinned_span: None,
            suppress_menu_up: false,
            escape_captured: false,
            outside_captured: false,
            visibility: Visibility::default(),
            held_up: false,
            tray_menu: false,
            popup_dip: PANEL_SIZE_DIP,
            actions: Vec::new(),
            editing: false,
            press: None,
            seek: None,
            wheel: WheelGesture::default(),
            tip: Bubble::default(),
            flight: None,
            pointer_at: (0, 0),
            slide: None,
            edge: None,
            scroll: 0.0,
            max_scroll: 0.0,
            page: 0,
            page_count: 1,
            intro: false,
            motion: BarMotionPrefs::default().resolve(false),
            launching: None,
            appearance,
            fullscreen: false,
            fullscreen_notice: false,
            fullscreen_window: 0,
            reveal: EdgeReveal::default(),
            pointer_on_window: false,
            held: false,
            captured: None,
            side: Side::Nothing,
            thread: Rect::default(),
            region: Vec::new(),
            released: false,
        };
        screen.reserve();
        Ok(screen)
    }

    /// Where the pill is on screen; `None` while the bar is not shown.
    pub fn pill_anchor(&self) -> Option<super::pill_window::Anchor> {
        if !self.bar.shown {
            return None;
        }
        let scale = self.scale();
        let hit = self.bar.session.frame().hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Echo)))?;
        let (area, card, _) = self.geometry();
        let px = |v: f32| (v * scale).round() as i32;
        let (x, y) = (card.left + px(hit.rect.x), card.top + px(hit.rect.y));
        Some(super::pill_window::Anchor {
            pill: Rect::new(x, y, x + px(hit.rect.w), y + px(hit.rect.h)),
            card,
            area,
            dock: self.config.dock,
            scale,
        })
    }

    fn pill_spot(&self, data: &BarData) -> Option<super::bar_layout_view::PillSpot> {
        let r = self.bar.rect;
        let length = if self.bar.vertical { r.height() } else { r.width() } as f32 / self.scale();
        super::bar_layout_view::pill_spot(data, self.bar.vertical, length, self.page)
    }

    /// The shown bar has the pill on another screen, or scrolled out.
    pub fn pill_away(&self, data: &BarData) -> bool {
        self.bar.shown && self.pill_spot(data).is_none_or(|s| !s.is_seen(self.page, self.scroll))
    }

    /// Turns or scrolls the bar to the pill, at once, and draws it there. `Err` says why there is
    /// no pill to show.
    pub fn show_pill(&mut self, cx: &mut Context<'_>) -> std::result::Result<super::pill_window::Anchor, &'static str> {
        if self.fullscreen {
            return Err("a fullscreen app");
        }
        if !self.bar.shown {
            return Err("the bar is hidden");
        }
        if self.editing {
            return self.pill_anchor().ok_or("the bar is being edited");
        }
        let spot = self.pill_spot(cx.data).ok_or("no pill in the layout")?;
        let scroll = spot.scroll_to(self.scroll);
        let there = (self.page, self.scroll) == (spot.page, scroll) && self.slide.is_none();
        if !there || self.pill_anchor().is_none() {
            self.show_page(spot.page);
            self.scroll = scroll;
            if let Err(e) = self.paint(cx, IslandKind::Bar) {
                warn!("cannot paint the bar: {e}");
            }
            self.update_region(cx.data);
        }
        self.pill_anchor().ok_or("the pill does not fit on its screen")
    }

    /// Where the icon is on the tray popup, in screen pixels: its program opens its menu there.
    /// `x`, `y` (monitor px) stand in when it was not drawn.
    fn tray_icon_rect(&self, index: usize, x: i32, y: i32) -> Rect {
        let scale = self.scale();
        let hit = self.panel.session.frame().hits.iter().find(|h| h.action == Some(Msg::Tray(index)));
        let origin = (self.monitor.rect.left, self.monitor.rect.top);
        let Some(r) = hit.map(|h| h.rect) else {
            let (x, y) = (origin.0 + x, origin.1 + y);
            return Rect::new(x - 12, y - 12, x + 12, y + 12);
        };
        let (left, top) = (origin.0 + self.panel.rect.left, origin.1 + self.panel.rect.top);
        super::bar_tray::to_px(r, (left, top), scale)
    }

    /// Where programs are told their icon is until one is clicked: the tray button, or the middle
    /// of the bar.
    pub fn tray_anchor(&self) -> Rect {
        let (_, card, _) = self.geometry();
        let hit = self.bar.session.frame().hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Tray)));
        match hit {
            Some(h) => super::bar_tray::to_px(h.rect, (card.left, card.top), self.scale()),
            None => super::bar_tray::middle(card, matches!(self.config.dock, Dock::Left | Dock::Right)),
        }
    }

    /// Where the button of `action` is on the shown bar, in screen pixels, and the bar's edge.
    pub fn button_anchor(&self, action: &Msg) -> Option<(Rect, Dock)> {
        let hit = self.bar.session.frame().hits.iter().find(|h| h.action.as_ref() == Some(action))?;
        let (_, card, _) = self.geometry();
        let r = super::bar_tray::to_px(hit.rect, (card.left, card.top), self.scale());
        // Scrolled out of a bar screen that holds more than fits.
        let whole = |c: &echo_ui::Rect| {
            let h = hit.rect;
            h.x >= c.x - 1.0 && h.right() <= c.right() + 1.0 && h.y >= c.y - 1.0 && h.bottom() <= c.bottom() + 1.0
        };
        if !hit.clip.as_ref().is_none_or(whole) {
            return None;
        }
        // Another screen of the bar.
        let seen = r.left >= card.left - 1
            && r.right <= card.right + 1
            && r.top >= card.top - 1
            && r.bottom <= card.bottom + 1;
        (self.bar.shown && seen).then_some((r, self.config.dock))
    }

    /// The pill, whatever it shows, when it can be seen.
    pub fn pill_place(&self) -> Option<(Rect, Dock)> {
        let card = Msg::Card(CardMsg::Open);
        self.button_anchor(&Msg::Open(PanelKind::Echo)).or_else(|| self.button_anchor(&card))
    }

    /// Where `.exe`/`.lnk` drops can pin an app: the shown bar outside edit mode and outside
    /// non-pinned widgets (and any open popup), in screen pixels.
    pub fn pin_area(&self) -> Option<(Rect, Vec<Rect>)> {
        if !self.bar.shown || self.editing {
            return None;
        }
        let origin = self.monitor.rect;
        let bar = Rect::new(
            origin.left + self.bar.rect.left,
            origin.top + self.bar.rect.top,
            origin.left + self.bar.rect.right,
            origin.top + self.bar.rect.bottom,
        );
        let scale = self.scale();
        let bounds = self.bar.session.frame().bounds;
        let mut blocked: Vec<Rect> = self
            .bar
            .session
            .frame()
            .hits
            .iter()
            .filter(|h| match &h.action {
                Some(Msg::Activate(_)) | Some(Msg::Action(ActionMsg::Shortcut(_))) => false,
                Some(_) => true,
                None => h.rect != bounds,
            })
            .map(|h| {
                let r = h.clip.map_or(h.rect, |c| h.rect.intersect(&c));
                super::bar_tray::to_px(r, (bar.left, bar.top), scale)
            })
            .filter(|r| !r.is_empty())
            .collect();
        if self.panel.shown && !self.panel.rect.is_empty() {
            blocked.push(Rect::new(
                origin.left + self.panel.rect.left,
                origin.top + self.panel.rect.top,
                origin.left + self.panel.rect.right,
                origin.top + self.panel.rect.bottom,
            ));
        }
        Some((bar, blocked))
    }

    pub fn pin_slot_at(&self, x: i32, y: i32, prev_gap: Option<usize>) -> Option<usize> {
        if !self.bar.shown || self.editing {
            return None;
        }
        let origin = self.monitor.rect;
        let bar = Rect::new(
            origin.left + self.bar.rect.left,
            origin.top + self.bar.rect.top,
            origin.left + self.bar.rect.right,
            origin.top + self.bar.rect.bottom,
        );
        if !bar.contains(x, y) {
            return None;
        }
        let scale = self.scale();
        let pos = if self.bar.vertical { (y - bar.top) as f32 / scale } else { (x - bar.left) as f32 / scale };
        let (lo, hi) = self.pinned_span?;
        if pos < lo || pos > hi {
            return None;
        }
        let base = self.resting_pinned_slots.first().map_or(0, |s| s.0);
        let slots: Vec<(f32, f32)> = self.resting_pinned_slots.iter().map(|&(_, a, b)| (a, b)).collect();
        let local_prev = prev_gap.and_then(|g| g.checked_sub(base));
        bar_apps::drop_slot(&slots, None, pos, local_prev).map(|(_, gap)| base + gap)
    }

    pub fn land_app_icon(&mut self, id: ImageId) {
        self.bar.pending_land = Some(id);
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// The pointer is on the newest copy or on its preview.
    pub fn on_card(&self) -> bool {
        let (x, y) = self.pointer_at;
        let scale = self.scale();
        let at = Point::new((x - self.bar.rect.left) as f32 / scale, (y - self.bar.rect.top) as f32 / scale);
        let hit = || self.bar.session.frame().hit_test(at).and_then(|h| h.action.as_ref());
        let on_pill = || matches!(hit(), Some(Msg::Card(_)));
        self.pointer_on_window && (self.card_open() && self.panel.rect.contains(x, y) || on_pill())
    }

    pub fn card_open(&self) -> bool {
        self.panel_open && self.panel_kind == PanelKind::Card
    }

    /// Whether another popup or edit mode is in the way of the preview.
    pub fn busy(&self) -> bool {
        self.editing || self.panel_open && self.panel_kind != PanelKind::Card
    }

    /// Lets `card` fly from the pointer to the pill. False when it cannot: the pill shows it anyway.
    pub fn fly(&mut self, gfx: &Gfx, theme: &Theme, card: &BarCard) -> bool {
        self.end_flight(true);
        let (Some((pill, _)), Some(from)) = (self.pill_place(), self.overlay.pointer()) else { return false };
        let origin = self.monitor.rect;
        if !Rect::new(0, 0, origin.width(), origin.height()).contains(from.0, from.1) {
            return false;
        }
        let to = (
            (pill.left + pill.right) as f32 / 2.0 - origin.left as f32,
            (pill.top + pill.bottom) as f32 / 2.0 - origin.top as f32,
        );
        let from = (from.0 as f32, from.1 as f32);
        match Flight::start(gfx, self._target.root(), card, (theme, self.scale()), from, to) {
            Ok(flight) => self.flight = Some(flight),
            Err(e) => warn!("clipboard flight: {e}"),
        }
        self.flight.is_some()
    }

    /// Takes the card away once it landed, or `now`. Returns how long it still flies.
    pub fn end_flight(&mut self, now: bool) -> Option<Duration> {
        let left = self.flight.as_ref()?.left();
        if !now && !left.is_zero() {
            return Some(left);
        }
        if let Some(Err(e)) = self.flight.take().map(|f| f.end(self._target.root())) {
            warn!("clipboard flight: {e}");
        }
        None
    }

    /// A drag took the pointer: the release of the button will not come.
    pub fn forget_press(&mut self) {
        self.held = false;
        self.captured = None;
        let away = Input::at(Point::new(-1000.0, -1000.0)).release(Button::Left);
        let _ = self.bar.session.step(&away);
    }

    /// The menu a tray program had open is gone: the popup closes with the focus again.
    pub fn tray_menu_closed(&mut self) {
        self.tray_menu = false;
    }

    /// On a button that opens and closes the clipboard popup itself.
    pub fn over_clipboard(&self, x: i32, y: i32) -> bool {
        let scale = self.scale();
        let at = Point::new((x - self.bar.rect.left) as f32 / scale, (y - self.bar.rect.top) as f32 / scale);
        self.bar.session.frame().hit_test(at).is_some_and(|h| matches!(h.action, Some(Msg::Clipboard { .. })))
    }

    /// Whether the monitor-local pixel is on the pill.
    pub fn over_pill(&self, x: i32, y: i32) -> bool {
        let scale = self.scale();
        let at = Point::new((x - self.bar.rect.left) as f32 / scale, (y - self.bar.rect.top) as f32 / scale);
        let mut hits = self.bar.session.frame().hits.iter();
        hits.any(|h| matches!(h.action, Some(Msg::Open(PanelKind::Echo))) && h.rect.contains(at))
    }

    pub fn has_pill(&self, data: &BarData) -> bool {
        let (_, card, _) = self.geometry();
        let scale = self.scale();
        let length = if self.bar.vertical { card.height() } else { card.width() } as f32 / scale;
        super::bar_layout_view::pill_spot(data, self.bar.vertical, length, self.page).is_some()
    }

    pub fn has_pointer(&self) -> bool {
        let origin = self.monitor.rect;
        let area = Rect::new(0, 0, origin.width(), origin.height());
        self.overlay.pointer().is_some_and(|(x, y)| area.contains(x, y))
    }

    pub fn pointer_over_notif(&self) -> bool {
        self.notif.shown
            && !self.notif.closing
            && self.overlay.pointer().is_some_and(|(x, y)| self.notif.rect.contains(x, y))
    }

    pub fn wiggle_bell(&mut self) {
        self.wiggle_bell_due = true;
    }

    fn notif_pill_rect(&self, data: &BarData, card: Rect) -> Option<Rect> {
        let scale = self.scale();
        if self.bar.shown {
            if let Some(hit) =
                self.bar.session.frame().hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Echo)))
            {
                let px = |v: f32| (v * scale).round() as i32;
                let (x, y) = (card.left + px(hit.rect.x), card.top + px(hit.rect.y));
                return Some(Rect::new(x, y, x + px(hit.rect.w), y + px(hit.rect.h)));
            }
        }
        let length = if self.bar.vertical { card.height() } else { card.width() } as f32 / scale;
        let spot = super::bar_layout_view::pill_spot(data, self.bar.vertical, length, self.page)?;
        let lead = super::bar_layout_view::insets(self.editing).0;
        let pages = echo_core::bar_edit::place::screens(&data.layout.entries).len();
        let scroll = if spot.page == self.page && spot.page + 1 == pages {
            (self.scroll as f32).min(spot.max_scroll)
        } else {
            0.0
        };
        let along = lead + (spot.x - scroll).clamp(0.0, (spot.room - spot.width).max(0.0));
        let px = |v: f32| (v * scale).round() as i32;
        let cross_card = if self.bar.vertical { card.width() } else { card.height() } as f32 / scale;
        let cross_face = if self.bar.vertical { 48.0 } else { 44.0 };
        let inset = ((cross_card - cross_face) / 2.0).max(0.0);
        let (off, cross_off, span, thick) = (px(along), px(inset), px(spot.width), px(cross_face));
        Some(if self.bar.vertical {
            Rect::new(card.left + cross_off, card.top + off, card.left + cross_off + thick, card.top + off + span)
        } else {
            Rect::new(card.left + off, card.top + cross_off, card.left + off + span, card.top + cross_off + thick)
        })
    }

    fn notif_plan(
        &self,
        data: &BarData,
        notif: &echo_core::notifications::WindowsNotification,
        pill_obstacles: &[Rect],
        gfx: &Gfx,
    ) -> Option<geometry::NotifPlan> {
        let (area, card, _) = self.geometry();
        let pill = self.notif_pill_rect(data, card)?;
        let origin = self.monitor.rect;
        let mut obstacles: Vec<Rect> = pill_obstacles.iter().map(|&r| local(r, origin)).collect();
        if self.panel.shown && !self.panel.rect.is_empty() {
            obstacles.push(self.panel.rect);
        }
        let dpi = self.monitor.dpi;
        let (w_dip, h_dip) = super::pill_notif::size_dip(notif, gfx);
        geometry::notif_card(
            local(card, origin),
            self.bar.shown,
            local(pill, origin),
            local(area, origin),
            (px(w_dip, dpi), px(h_dip, dpi)),
            self.config.dock,
            px(PANEL_GAP_DIP, dpi),
            super::pill_notif::RADIUS * self.scale(),
            &obstacles,
        )
    }

    pub fn notif_blocked(
        &self,
        data: &BarData,
        notif: &echo_core::notifications::WindowsNotification,
        pill_obstacles: &[Rect],
        gfx: &Gfx,
    ) -> bool {
        self.has_pill(data) && self.notif_plan(data, notif, pill_obstacles, gfx).is_none()
    }

    pub fn arrange_notif(
        &mut self,
        data: &BarData,
        notif: Option<&echo_core::notifications::WindowsNotification>,
        pill_obstacles: &[Rect],
        gfx: &Gfx,
    ) -> bool {
        let plan = notif.and_then(|n| self.notif_plan(data, n, pill_obstacles, gfx));
        let active = if plan.is_some() { notif } else { None };
        let changed = match self.notif.arrange(plan, active, self.scale()) {
            Ok(changed) => changed,
            Err(e) => {
                warn!("cannot place notification card: {e}");
                false
            }
        };
        if changed {
            self.update_region(data);
        }
        changed
    }

    pub fn poll_notif_close(&mut self) -> bool {
        match self.notif.poll_close() {
            Ok(done) => {
                if done {
                    self.released = true;
                }
                done
            }
            Err(e) => {
                warn!("notification close poll: {e}");
                false
            }
        }
    }
    /// Turns inline IME on while the pill is typed into; `caret` is in bar DIPs.
    pub fn set_inline_ime(&self, caret: Option<f32>) {
        let at = caret.map(|x| (self.bar.rect.left + (x * self.scale()) as i32, self.bar.rect.top));
        self.overlay.set_inline_ime(at);
    }

    /// True once after a closed panel's picture was freed.
    pub fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released)
    }

    pub fn take_actions(&mut self) -> Vec<Msg> {
        std::mem::take(&mut self.actions)
    }
    pub fn open_app(&mut self, index: usize) {
        self.panel_kind = PanelKind::App(index);
        self.apps.key.clear();
        self.apps.hover.cancel();
        self.panel_open = true;
        self.sync_captures();
    }
    /// Sizes the popup to its content, and follows its app when the buttons move.
    pub fn fit_panel(&mut self, data: &BarData) {
        self.pinned_count = data.apps.iter().take_while(|a| a.pinned).count();
        if self.panel_open && self.panel_kind == PanelKind::Quick {
            self.popup_dip = super::quick_view::size_dip(data);
            self.sync_captures();
            return;
        }
        if self.panel_open && self.panel_kind == PanelKind::Card {
            self.popup_dip = super::clip::pill::panel_size(data);
            self.sync_captures();
            return;
        }
        if self.panel_open && self.panel_kind == PanelKind::Tray {
            self.popup_dip = super::bar_tray::size_dip(data.tray.len(), data.tray_menu.is_some());
            self.sync_captures();
            return;
        }
        if self.panel_open && self.panel_kind == PanelKind::Keyboard {
            self.popup_dip = super::quick_view::keyboard_size_dip(data);
            self.sync_captures();
            return;
        }
        if self.panel_open && self.panel_kind == PanelKind::Aliases {
            self.popup_dip = data.actions.aliases_panel.size_dip();
            self.sync_captures();
            return;
        }
        if self.panel_open && self.panel_kind == PanelKind::Recorder {
            self.popup_dip = super::actions_view::recorder_panel_size(&data.actions);
            self.sync_captures();
            return;
        }
        if let Some(size) = self.tool_popup().and_then(|k| super::popups::size(k, data)) {
            self.popup_dip = size;
            self.sync_captures();
            return;
        }
        let Some(index) = popup_button(self.panel_kind).filter(|_| self.panel_open) else {
            self.sync_captures();
            return;
        };
        let same = |a: &view::AppButton| a.key == self.apps.key;
        let found = match data.apps.get(index) {
            Some(a) if self.apps.key.is_empty() || same(a) => Some(index),
            _ => data.apps.iter().position(same),
        };
        let Some(found) = found else {
            self.panel_open = false;
            self.sync_captures();
            return;
        };
        self.apps.key = data.apps[found].key.clone();
        let (kind, size) = match self.panel_kind {
            PanelKind::AppMenu(_) => {
                let rows = data.menu.as_ref().map_or(0.0, |m| bar_apps::menu_rows(&m.items).0);
                (PanelKind::AppMenu(found), (bar_apps::MENU_WIDTH, rows))
            }
            _ => (PanelKind::App(found), bar_apps::preview_size(data.apps[found].windows.len())),
        };
        self.panel_kind = kind;
        self.popup_dip = (size.0.ceil() as i32, size.1.ceil() as i32);
        self.sync_captures();
    }
    /// Opens or closes a popup the pointer has been resting on long enough.
    pub fn poll_hover(&mut self, now_ms: u32, data: &BarData) -> Topics {
        match self.apps.poll(u64::from(now_ms)) {
            // Only resting on an icon must not take a running test off the screen, and so end it.
            Some(HoverChange::Open(i))
                if !self.editing && !self.works(false) && data.apps.get(i).is_some_and(|a| !a.windows.is_empty()) =>
            {
                self.apps.key = data.apps[i].key.clone();
                self.open_panel(PanelKind::App(i));
                PANEL
            }
            Some(HoverChange::Close) if popup_button(self.panel_kind).is_some() => {
                self.close_panel();
                PANEL
            }
            _ => Topics::NONE,
        }
    }
    /// Live window pictures over the preview cards.
    fn sync_previews(&mut self, data: &BarData) {
        let windows: Vec<(u64, bool)> = match self.panel_kind {
            PanelKind::App(i) if self.panel.shown => data.apps.get(i).map_or_else(Vec::new, |a| {
                let has_media = data.actions.music.is_some();
                a.windows.iter().map(|w| (w.0, has_media && data.media_window == Some(w.0))).collect()
            }),
            _ => Vec::new(),
        };
        let window = self.overlay.show_window().0 as usize as u64;
        let scale = self.scale();
        self.apps.previews(window, self.panel.rect, scale, &windows);
    }
    pub fn open_panel(&mut self, kind: PanelKind) {
        self.tray_menu = false;
        self.panel_kind = kind;
        self.panel_open = true;
        self.sync_captures();
    }
    /// Starts the launch hop of this program's icon.
    pub fn launching(&mut self, name: &str) {
        self.launching = Some((name.to_string(), std::time::Instant::now()));
    }
    fn hop(&mut self, data: &BarData) -> Result<()> {
        let Some((name, since)) = &self.launching else { return Ok(()) };
        let app = data.apps.iter().find(|a| &a.name == name);
        let done = since.elapsed() > Duration::from_secs(10) || app.is_none_or(|a| a.running);
        let icon = app.filter(|_| !done).and_then(|a| a.icon);
        if done {
            self.launching = None;
        }
        let compositor = self.bar.visual.Compositor()?;
        let scale = self.scale();
        match &mut self.bar.layers {
            Some(layers) => layers.bounce(&compositor, icon, self.motion, scale),
            None => Ok(()),
        }
    }
    /// Pointer effects: magnification and the press squash.
    fn feel(&mut self, pointer: Option<(i32, i32)>, kind: MouseKind) -> Result<()> {
        let compositor = self.bar.visual.Compositor()?;
        let scale = self.scale();
        let (rect, vertical, motion) = (self.bar.rect, self.bar.vertical, self.motion);
        let over = pointer.filter(|&(x, y)| self.bar.shown && rect.contains(x, y));
        let Some(layers) = &mut self.bar.layers else { return Ok(()) };
        let along = over.map(|(x, y)| if vertical { (y - rect.top) as f32 } else { (x - rect.left) as f32 });
        layers.pointer(&compositor, along)?;
        match kind {
            MouseKind::Down(MouseButton::Left) => {
                let id = over
                    .and_then(|(x, y)| layers.icon_at((x - rect.left) as f32 / scale, (y - rect.top) as f32 / scale));
                layers.press(&compositor, id, motion)
            }
            MouseKind::Up(MouseButton::Left) | MouseKind::Leave => layers.press(&compositor, None, motion),
            _ => Ok(()),
        }
    }
    fn slide_in(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.intro) {
            return Ok(());
        }
        let Some(layers) = &self.bar.layers else { return Ok(()) };
        let pointer = self.overlay.pointer();
        let rect = self.bar.rect;
        let along = pointer.map_or(0, |(x, y)| if self.bar.vertical { y - rect.top } else { x - rect.left });
        let scale = self.scale();
        layers.slide_in(&self.bar.visual.Compositor()?, self.motion, along as f32 / scale, self.config.dock, scale)
    }
    pub fn quick_open(&self) -> bool {
        self.panel_open && self.panel_kind == PanelKind::Quick
    }
    pub fn bar_menu_open(&self) -> bool {
        self.panel_open && matches!(self.panel_kind, PanelKind::BarMenu { .. })
    }
    pub fn bar_menu_key(&mut self, vk: u16, shift: bool) -> Topics {
        if !self.bar_menu_open() {
            return Topics::NONE;
        }
        if vk == 0x1B {
            self.close_panel();
            return PANEL;
        }
        let Some(mut key) = super::host::map_key(vk) else {
            return Topics::NONE;
        };
        let mut shift = shift;
        if matches!(key, Key::Up | Key::Down) {
            shift = key == Key::Up;
            key = Key::Tab;
        }
        let mut changed = Topics::NONE;
        let input = Input::default().with_key(KeyPress { key, mods: Mods { shift, ctrl: false, alt: false } });
        for action in self.panel.input(&input, &mut changed) {
            if let Msg::BarMenu(item) = action {
                self.close_panel();
                changed |= PANEL;
                self.actions.push(Msg::BarMenu(item));
            }
        }
        changed
    }
    /// What to repaint for a turn of the recorder's spinner: the chip's bar, its popup, or nothing
    /// while neither can be seen.
    pub fn recorder_parts(&self) -> Topics {
        let chip = |h: &echo_ui::Hit<Msg>| h.action == Some(Msg::Open(PanelKind::Recorder));
        let bar = if self.bar.shown && self.bar.session.frame().hits.iter().any(chip) { DATA } else { Topics::NONE };
        bar | if self.tool_popup() == Some(PanelKind::Recorder) { PANEL } else { Topics::NONE }
    }
    /// Something in the popup goes on that must not end by a click elsewhere: an alias being
    /// edited (`aliases`), a speed test started there.
    fn works(&self, aliases: bool) -> bool {
        (aliases && self.aliases_open()) || (self.network_open() && super::speedtest::app().held_by_popup())
    }
    pub fn network_open(&self) -> bool {
        self.tool_popup() == Some(PanelKind::Network)
    }
    pub fn aliases_open(&self) -> bool {
        self.panel_open && self.panel_kind == PanelKind::Aliases
    }
    pub fn sync_aliases_size(&mut self, data: &BarData) -> bool {
        if !self.aliases_open() {
            return false;
        }
        let target = data.actions.aliases_panel.size_dip();
        if self.popup_dip == target {
            return false;
        }
        self.popup_dip = target;
        self.arrange();
        true
    }
    pub fn aliases_key(&mut self, vk: u16, shift: bool, ctrl: bool) -> Topics {
        let Some(key) = super::host::map_key(vk) else { return Topics::NONE };
        let press = echo_ui::KeyPress { key, mods: echo_ui::Mods { shift, ctrl, alt: false } };
        let input = if key == echo_ui::Key::Char('V') && ctrl {
            let Ok(Some(text)) = echo_platform::screen::get_clipboard_text() else { return Topics::NONE };
            Input::default().with_paste(&text)
        } else {
            Input::default().with_key(press)
        };
        let mut changed = Topics::NONE;
        let _ = self.panel.input(&input, &mut changed);
        changed | PANEL
    }
    pub fn aliases_char(&mut self, ch: char) -> Topics {
        if ch.is_control() {
            return Topics::NONE;
        }
        let mut buf = [0u8; 4];
        let input = Input::default().with_text(ch.encode_utf8(&mut buf));
        let mut changed = Topics::NONE;
        let _ = self.panel.input(&input, &mut changed);
        changed | PANEL
    }
    /// The widget popup that is open, if any: those take the keyboard.
    pub fn tool_popup(&self) -> Option<PanelKind> {
        Some(self.panel_kind).filter(|&k| self.panel_open && super::popups::is_popup(k))
    }
    /// Tab, Enter, Space and editing keys inside a popup.
    pub fn popup_key(&mut self, key: Key, shift: bool, ctrl: bool, paste: Option<&str>) -> Topics {
        let mut changed = Topics::NONE;
        let mut input = Input::default().with_key(KeyPress { key, mods: Mods { shift, ctrl, alt: false } });
        if let Some(text) = paste {
            input = input.with_paste(text);
        }
        let actions = self.panel.input(&input, &mut changed);
        self.actions.extend(actions);
        changed | PANEL
    }
    /// Typed character forwarded to an immediate-mode popup.
    pub fn popup_char(&mut self, ch: char) -> Topics {
        if ch.is_control() {
            return Topics::NONE;
        }
        let mut buf = [0u8; 4];
        let input = Input::default().with_text(ch.encode_utf8(&mut buf));
        let mut changed = Topics::NONE;
        let actions = self.panel.input(&input, &mut changed);
        self.actions.extend(actions);
        changed | PANEL
    }
    pub fn sync_ipcalc_size(&mut self, data: &BarData) -> bool {
        if self.tool_popup() != Some(PanelKind::IpCalc) {
            return false;
        }
        let Some(target) = super::popups::size(PanelKind::IpCalc, data) else {
            return false;
        };
        if self.popup_dip == target {
            return false;
        }
        self.popup_dip = target;
        self.arrange();
        true
    }
    /// False when the keyboard was wanted and Windows would not give it.
    pub fn set_keyboard(&self, on: bool) -> bool {
        self.overlay.set_keyboard(on)
    }
    /// Slides an auto-hiding bar in or out, as what is going on now asks. `below` is the pill's
    /// window: a revealed bar stays under it.
    pub fn sync_visibility(&mut self, outside: Raise, below: Option<isize>, now_ms: u32) -> Topics {
        self.held_up = outside.pill_input || outside.voice || outside.assistant || outside.menu;
        let holds = Raise {
            popup: self.panel_open || self.editing,
            pointer: self.reveal.revealed() || self.pointer_over(),
            pressed: self.held,
            ..outside
        };
        self.turn(&holds, below, now_ms)
    }

    /// Shows a hidden bar, so the pill can be typed into or show voice mode. `sync_visibility`
    /// takes over right after.
    pub fn summon(&mut self, cx: &mut Context<'_>, now_ms: u32) {
        if self.config.mode != BarMode::AutoHide || self.fullscreen {
            return;
        }
        let shown = self.bar.shown;
        self.turn(&Raise { pill_input: true, ..Raise::default() }, None, now_ms);
        if shown {
            return;
        }
        self.arrange();
        if let Err(e) = self.paint(cx, IslandKind::Bar) {
            warn!("cannot paint the bar: {e}");
        }
        self.update_region(cx.data);
    }

    fn turn(&mut self, holds: &Raise, below: Option<isize>, now_ms: u32) -> Topics {
        let before = self.visibility.phase();
        let slide_ms = if self.motion.slide.is_some() { BAR_SLIDE_MS } else { 0 };
        let after = self.visibility.update(self.config.mode, holds, self.fullscreen, now_ms, slide_ms);
        if before == after {
            return Topics::NONE;
        }
        // The glide back is only needed from half way; a hidden bar comes in with its pieces.
        let moved = match (before, after) {
            (_, Phase::Hiding) => self.glide(true, slide_ms),
            (Phase::Hiding, Phase::Revealing | Phase::Shown) => self.glide(false, slide_ms),
            (Phase::Hidden, _) => self.glide(false, 0),
            _ => Ok(()),
        };
        if let Err(e) = moved {
            warn!("bar slide: {e}");
        }
        // Only an auto-hiding bar competes for the edge; re-order at the two ends of a trip.
        // Not over the menu a tray program has open: that one was lifted above the bar.
        if self.config.mode == BarMode::AutoHide && !holds.menu && (before == Phase::Hidden || after == Phase::Hidden) {
            self.overlay.raise(below);
        }
        LAYOUT
    }

    /// Moves the bar's island off its edge, or back.
    fn glide(&self, out: bool, ms: u32) -> Result<()> {
        let r = self.bar.rect;
        let (mut x, mut y) = (0.0, 0.0);
        if out {
            match self.config.dock {
                Dock::Bottom => y = r.height() as f32,
                Dock::Top => y = -r.height() as f32,
                Dock::Left => x = -r.width() as f32,
                Dock::Right => x = r.width() as f32,
            }
        }
        let to = Vector3 { X: x, Y: y, Z: 0.0 };
        let visual: Visual = self.bar.glass.visual().cast()?;
        let property = HSTRING::from("Offset");
        if ms == 0 {
            visual.StopAnimation(&property)?;
            return visual.SetOffset(to);
        }
        let a = self.bar.visual.Compositor()?.CreateVector3KeyFrameAnimation()?;
        a.InsertKeyFrame(1.0, to)?;
        a.SetDuration(TimeSpan { Duration: i64::from(ms) * 10_000 })?;
        visual.StartAnimation(&property, &a)
    }

    /// Whether the pointer is over the bar or its popup, gaps included.
    fn pointer_over(&self) -> bool {
        let Some((x, y)) = self.overlay.pointer() else { return false };
        [&self.bar, &self.panel].iter().any(|i| i.shown && i.rect.contains(x, y))
    }

    /// The focus is now on `front`: closes the popup unless something holds it. True when it closed something.
    pub fn focus_moved(&mut self, front: Front, work: bool) -> bool {
        let loses = |s: &Screen| {
            let hold = Hold { work: s.works(work), tray_menu: s.tray_menu };
            popup_closes(FocusLoss::Front(front), hold)
        };
        if !self.dismissible() || !loses(self) {
            return false;
        }
        self.close_panel();
        true
    }

    pub fn owns(&self, id: isize) -> bool {
        self.overlay.owns(id)
    }

    /// What the window `id` with the focus is to this screen.
    pub fn front(&self, id: isize) -> Option<Front> {
        if self.overlay.owns(id) {
            Some(Front::Ours)
        } else {
            self.overlay.returned_to(id).then_some(Front::Returned)
        }
    }

    /// An open popup or menu; the widget gallery stays until it is closed by hand.
    fn dismissible(&self) -> bool {
        self.panel_open && self.panel_kind != PanelKind::Gallery
    }

    pub fn close_panel(&mut self) {
        self.tray_menu = false;
        self.apps.hover.cancel();
        self.menu_anchor = None;
        self.panel_open = false;
        self.sync_captures();
    }

    pub fn is_menu_open(&self) -> bool {
        self.panel_open && matches!(self.panel_kind, PanelKind::AppMenu(_))
    }

    pub fn is_preview_open(&self) -> bool {
        self.panel_open && matches!(self.panel_kind, PanelKind::App(_))
    }

    pub fn close_menu(&mut self) -> bool {
        if self.is_menu_open() {
            self.close_panel();
            true
        } else {
            false
        }
    }

    pub fn close_dismissible(&mut self) -> bool {
        if self.dismissible() {
            self.close_panel();
            true
        } else {
            false
        }
    }

    pub fn outside_click(&mut self, x: i32, y: i32, work: bool) -> bool {
        let hold = Hold { work: self.works(work), tray_menu: self.tray_menu };
        if !self.dismissible() || !popup_closes(FocusLoss::OutsideClick, hold) {
            return false;
        }
        let (lx, ly) = (x - self.monitor.rect.left, y - self.monitor.rect.top);
        if (self.panel.shown && self.panel.rect.contains(lx, ly))
            || (self.notif.shown && !self.notif.closing && self.notif.rect.contains(lx, ly))
            || (self.bar.shown && self.bar.rect.contains(lx, ly))
        {
            return false;
        }
        // The clicked window gets the keyboard; handing it back elsewhere would race the click.
        self.overlay.clicked_outside(x, y);
        self.close_panel();
        true
    }

    fn sync_captures(&mut self) {
        // Widget drags and length resizes both cancel on Esc.
        let drag_edit = self.press.as_ref().is_some_and(|p| p.moved);
        let drag_app = self.apps.is_dragging_pinned();
        let menu = self.is_menu_open();
        let want_esc = drag_edit || drag_app || menu;
        if want_esc != self.escape_captured {
            self.overlay.capture_escape(want_esc);
            self.escape_captured = want_esc;
        }
        let outside = self.dismissible();
        if outside != self.outside_captured {
            self.overlay.capture_outside_click(outside);
            self.outside_captured = outside;
        }
    }

    fn pinned_slots(&self) -> Vec<(f32, f32)> {
        self.resting_pinned_slots.iter().map(|&(_, a, b)| (a, b)).collect()
    }
    pub fn appearance_changed(&mut self) {
        let on = self.appearance.transparency_enabled();
        let _ = self.bar.glass.set_transparency(on);
        let _ = self.notif.set_transparency(on);
        let _ = self.panel.glass.set_transparency(on);
    }
    pub fn id(&self) -> isize {
        self.overlay.id()
    }
    pub fn monitor(&self) -> Monitor {
        self.monitor
    }

    fn scale(&self) -> f32 {
        echo_gfx::metrics::dpi_scale(self.monitor.dpi)
    }

    /// Same monitor, resolution and DPI (the work area may differ).
    pub fn same_geometry(&self, m: &Monitor) -> bool {
        (self.monitor.handle, self.monitor.rect, self.monitor.dpi) == (m.handle, m.rect, m.dpi)
    }

    /// Asks Explorer for the strip (again), or only registers for its notices.
    pub fn reserve(&self) {
        let Some(a) = &self.appbar else { return };
        match self.config.mode {
            BarMode::Reserve => {
                let thickness = thickness_px(THICKNESS_DIP, self.monitor.dpi);
                a.place(self.monitor.rect, self.config.dock, thickness);
            }
            BarMode::AutoHide => a.register(),
        }
    }

    pub fn reregister(&self) {
        if let Some(a) = &self.appbar {
            a.reset();
        }
        self.overlay.set_bounds(self.monitor.rect);
        self.overlay.raise(None);
        self.reserve();
    }

    /// The work area without our own reservation: what popups are placed in.
    fn base_area(&self) -> Rect {
        self.granted.map_or(self.first_work, |strip| area_with_strip(self.monitor.work, strip))
    }

    pub fn work_area_changed(&mut self, monitors: &[Monitor]) {
        if let Some(m) = monitors.iter().find(|m| self.same_geometry(m)) {
            if m.work != self.monitor.work {
                info!("work area: {:?}", m.work);
                self.monitor.work = m.work;
                // Other bars moved: ours may have to as well.
                self.reserve();
            }
        }
    }

    /// Returns true if the strip moved.
    pub fn placed(&mut self, strip: Rect) -> bool {
        let moved = self.granted != Some(strip);
        if moved {
            info!("appbar: granted {strip:?}");
            self.granted = Some(strip);
        }
        moved
    }

    pub fn set_fullscreen(&mut self, on: bool) -> bool {
        self.fullscreen_notice = on;
        self.check_fullscreen()
    }

    /// Judges the notice by the foreground window; true if the answer changed.
    pub fn check_fullscreen(&mut self) -> bool {
        let on = echo_platform::windows::fullscreen::check(
            self.fullscreen_notice,
            self.monitor.handle,
            self.monitor.rect,
            &mut self.fullscreen_window,
        );
        let changed = on != self.fullscreen;
        if changed {
            info!("fullscreen app: {on}");
            self.fullscreen = on;
        }
        changed
    }

    /// Shows the gallery and lets the bar's widgets be moved.
    pub fn set_editing(&mut self, on: bool) {
        if self.press.as_ref().is_some_and(|p| matches!(p.what, Held::Gallery(..))) {
            self.cancel_drag();
        }
        self.editing = on;
        self.press = None;
        self.edge = None;
        self.panel.hover = None;
        self.panel_open = on;
        if on {
            self.panel_kind = PanelKind::Gallery;
        }
        self.sync_captures();
    }

    /// Where the bar stands between screens: a whole number at rest.
    fn position(&self) -> f32 {
        let Some(Slide { from, since }) = self.slide else { return self.page as f32 };
        let t = since.map_or(0.0, |s| (s.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0));
        from + (self.page as f32 - from) * bar_slide::ease(t)
    }

    fn go_to(&mut self, page: usize) {
        let page = page.min(self.page_count.max(1) - 1);
        if page == self.page {
            return;
        }
        let from = self.position();
        self.page = page;
        // A widget being dragged stays under the pointer only if the screen changes at once.
        let dragging = self
            .press
            .as_ref()
            .is_some_and(|p| p.moved && matches!(p.what, Held::Widget(_) | Held::Gallery(..) | Held::Group(_)));
        let still = echo_gfx::motion_prefs().reduced || dragging;
        self.slide = (!still).then_some(Slide { from, since: None });
    }

    /// One screen forward or back; the ends do not wrap.
    pub fn turn_page(&mut self, dir: i8) -> Topics {
        let next = wheel::turn(self.page, dir, self.page_count);
        if next == self.page {
            return Topics::NONE;
        }
        self.go_to(next);
        if self.editing {
            self.actions.push(Msg::Edit(EditMsg::ToScreen(String::new(), next)));
        }
        DATA
    }

    /// The wheel over the bar: scrolls the last screen while it has room to, else turns the screens.
    fn wheel_along(&mut self, px: f32, now: u64) -> Topics {
        let next = (self.scroll + f64::from(px)).clamp(0.0, f64::from(self.max_scroll));
        let last = self.page + 1 >= self.page_count;
        if self.page_count > 1 && !(last && next != self.scroll) {
            let dir = self.wheel.feed(px, now);
            return self.turn_page(dir);
        }
        self.scroll = next;
        DATA
    }

    /// The slide between screens and the drag held at an end of the bar.
    pub fn poll_motion(&mut self) -> Topics {
        let mut changed = Topics::NONE;
        // One repaint when the slide is over: the live layers take the pictures' place.
        if self.slide.and_then(|s| s.since).is_some_and(|s| s.elapsed() >= SLIDE) {
            self.slide = None;
            changed |= BAR_INPUT;
        }
        if let Some((dir, at)) = self.edge.filter(|e| Instant::now() >= e.1) {
            if self.page_count > 1 {
                changed |= self.turn_page(dir);
                self.edge = Some((dir, at + EDGE_PAUSE));
            } else {
                let next =
                    f64::from(echo_core::bar_edit::drag::edge_scroll(self.scroll as f32, self.max_scroll, dir, 1.0));
                if next != self.scroll {
                    self.scroll = next;
                    changed |= BAR_INPUT;
                    self.edge = Some((dir, Instant::now() + FRAME));
                } else {
                    self.edge = None;
                }
            }
        }
        changed
    }

    pub fn show_page(&mut self, page: usize) {
        self.slide = None;
        self.page = page;
        self.page_count = self.page_count.max(page + 1);
    }

    pub fn page(&self) -> usize {
        self.page
    }

    /// Takes a new mode, dock edge or length without rebuilding the windows.
    pub fn configure(&mut self, config: &BarConfig) {
        let old = self.config;
        if (old.mode, old.dock) != (config.mode, config.dock) {
            // The granted strip belongs to the old arrangement.
            self.first_work = match old.mode {
                BarMode::Reserve => self.base_area(),
                BarMode::AutoHide => self.monitor.work,
            };
            self.granted = None;
            self.reveal = EdgeReveal::default();
            if let Err(e) = self.glide(false, 0) {
                warn!("bar slide: {e}");
            }
        }
        self.config = *config;
        self.bar.vertical = matches!(config.dock, Dock::Left | Dock::Right);
        if let Some(a) = &self.appbar {
            if old.mode == BarMode::Reserve && config.mode == BarMode::AutoHide {
                a.unreserve();
            }
        }
        self.reserve();
    }

    /// Widgets on the bar in edit mode, DIPs along it, and the bar's length.
    pub fn slots(&self) -> (Vec<(String, f32, f32)>, f32) {
        let scale = self.scale();
        let vertical = self.bar.vertical;
        let length = if vertical { self.bar.rect.height() } else { self.bar.rect.width() } as f32 / scale;
        let list = self.bar.session.frame().hits.iter().filter_map(|h| match &h.action {
            Some(Msg::Edit(EditMsg::Select(id))) => {
                let (a, b) = if vertical { (h.rect.y, h.rect.h) } else { (h.rect.x, h.rect.w) };
                Some((id.clone(), a, a + b))
            }
            _ => None,
        });
        (list.collect(), length)
    }

    /// The group of `id` as named by its grip, if it has one.
    fn group_of(&self, id: &str) -> Option<Vec<String>> {
        self.bar.session.frame().hits.iter().find_map(|h| match &h.action {
            Some(Msg::Edit(EditMsg::SelectGroup(members))) if members.iter().any(|m| m == id) => Some(members.clone()),
            _ => None,
        })
    }

    /// Drops a widget, pinned-button or resize drag without changing anything; true if there was one.
    pub fn cancel_drag(&mut self) -> bool {
        self.edge = None;
        if self.press.as_ref().is_some_and(|p| matches!(p.what, Held::Gallery(..))) {
            // A later button-up must not turn a cancelled tile drag into a click.
            self.held = false;
            self.captured = None;
            let away = Input::default().release(Button::Left);
            let _ = self.panel.session.step(&away);
            self.panel.pending_input = Input::default();
            self.panel.pending_events.clear();
        }
        let app_drag = self.apps.cancel_drag();
        if app_drag {
            self.actions.push(Msg::AppDrag(None));
        }
        let edit_drag = match self.press.take().filter(|p| p.moved) {
            Some(press) => {
                match press.what {
                    Held::Widget(_) | Held::Gallery(..) | Held::Group(_) => {
                        self.actions.push(Msg::Edit(EditMsg::CancelDrag))
                    }
                    Held::Handle(_) => {
                        self.config.length_pct = press.length.1;
                        self.arrange();
                        self.actions.push(Msg::Edit(EditMsg::Resize(false)));
                    }
                }
                true
            }
            None => false,
        };
        self.sync_captures();
        edit_drag || app_drag
    }

    /// The length the bar would get with the pointer at `along` screen pixels.
    fn resized(&self, press: &Press, end: bool, along: i32) -> f64 {
        let delta = (along - press.start) as f32 / self.scale();
        let delta = if end { delta } else { -delta };
        let old = f64::from(press.length.1) / 100.0;
        edit::length_from_drag(old, press.length.0, delta, self.config.align == Align::Center)
    }

    /// What letting go of the held widget or group at `(x, y)` would do.
    fn release_at(&self, x: i32, y: i32, card: Option<&Msg>, held: &Held) -> Release {
        let ids = match held {
            Held::Widget(id) | Held::Gallery(id, _) => std::slice::from_ref(id),
            Held::Group(members) => members,
            Held::Handle(_) => return Release::OnBar,
        };
        let card = match card {
            Some(Msg::Edit(EditMsg::ToScreen(_, screen))) => Some(*screen),
            _ => None,
        };
        let (scale, bar) = (self.scale(), self.bar.rect);
        let dip = |v: i32| v as f32 / scale;
        let (x, y) = (dip(x - bar.left), dip(y - bar.top));
        release::release(
            x,
            y,
            dip(bar.width()),
            dip(bar.height()),
            card,
            !matches!(held, Held::Gallery(..)) && release::removable(ids),
        )
    }

    /// The drag of a widget or a length handle.
    fn edit_pointer(&mut self, x: i32, y: i32, kind: MouseKind, under: Option<Msg>, card: Option<Msg>) -> Topics {
        let scale = self.scale();
        let vertical = self.bar.vertical;
        let bar = self.bar.rect;
        let along = if vertical { y } else { x };
        let pos = (along - if vertical { bar.top } else { bar.left }) as f32 / scale;
        match kind {
            MouseKind::Down(MouseButton::Left) => {
                let (slots, length) = self.slots();
                let mut grab = (0.0, 0.0);
                let what = match card.as_ref() {
                    Some(Msg::Edit(EditMsg::Tile(id, variant, _))) => {
                        let width = if vertical { 36.0 } else { super::gallery_view::face_width(id, variant) };
                        grab = (width / 2.0, width);
                        Some(Held::Gallery(id.clone(), variant.clone()))
                    }
                    _ => match under {
                        Some(Msg::Edit(EditMsg::Select(id))) => {
                            // Alt picks up the whole group, as in the old bar.
                            match self.group_of(&id).filter(|_| echo_platform::modifiers::alt_down()) {
                                Some(members) => Some(Held::Group(members)),
                                None => {
                                    if let Some(s) = slots.iter().find(|s| s.0 == id) {
                                        grab = (pos - s.1, s.2 - s.1);
                                    }
                                    Some(Held::Widget(id))
                                }
                            }
                        }
                        Some(Msg::Edit(EditMsg::SelectGroup(members))) => Some(Held::Group(members)),
                        Some(Msg::Edit(EditMsg::Handle(end))) => Some(Held::Handle(end)),
                        _ => None,
                    },
                };
                if let Some(Held::Group(members)) = &what {
                    let shown = slots.iter().filter(|s| members.contains(&s.0));
                    let (a, b) = shown.fold((f32::MAX, f32::MIN), |(a, b), s| (a.min(s.1), b.max(s.2)));
                    grab = (pos - a, b - a);
                }
                let length = (length, self.config.length_pct);
                self.press = what.map(|what| Press {
                    what,
                    start: along,
                    origin: (x as f32 / scale, y as f32 / scale),
                    moved: false,
                    aim: None,
                    grab,
                    length,
                });
            }
            MouseKind::Up(MouseButton::Left) => {
                self.edge = None;
                let Some(press) = self.press.take().filter(|p| p.moved) else { return Topics::NONE };
                match press.what {
                    Held::Widget(_) | Held::Gallery(..) | Held::Group(_) => {
                        let (id, group) = match &press.what {
                            Held::Widget(id) | Held::Gallery(id, _) => (id.clone(), false),
                            Held::Group(members) => (members[0].clone(), true),
                            Held::Handle(_) => return Topics::NONE,
                        };
                        let drop = |id, to| {
                            Msg::Edit(match &press.what {
                                Held::Gallery(_, variant) => EditMsg::GalleryDrop(id, variant.clone(), to),
                                _ if group => EditMsg::DropGroup(id, to),
                                _ => EditMsg::Drop(id, to),
                            })
                        };
                        let msg = match self.release_at(x, y, card.as_ref(), &press.what) {
                            Release::Screen(i) => drop(id, Some(Drop::Screen(i))),
                            Release::Remove if group => Msg::Edit(EditMsg::RemoveGroup(id)),
                            Release::Remove => Msg::Edit(EditMsg::Remove(id)),
                            Release::Cancel => Msg::Edit(EditMsg::CancelDrag),
                            Release::OnBar => drop(id, None),
                        };
                        self.actions.push(msg);
                    }
                    Held::Handle(end) => {
                        let new = self.resized(&press, end, along);
                        self.config.length_pct = (new * 100.0).round() as u32;
                        self.actions.push(Msg::Edit(EditMsg::Length(new)));
                        self.actions.push(Msg::Edit(EditMsg::Resize(false)));
                        return LAYOUT | DATA;
                    }
                }
            }
            MouseKind::Leave => {}
            _ => {
                let Some(mut press) = self.press.take() else { return Topics::NONE };
                let was_moved = press.moved;
                // Away from the bar counts as dragging too, so that such a release can cancel.
                let across = if vertical { x - bar.left } else { y - bar.top };
                let thick = if vertical { bar.width() } else { bar.height() };
                press.moved |= if matches!(press.what, Held::Gallery(..)) {
                    echo_core::bar_edit::drag::gallery_moved(
                        press.origin,
                        (x as f32 / scale, y as f32 / scale),
                        DRAG_SLOP,
                    )
                } else {
                    (along - press.start).abs() as f32 / scale > DRAG_SLOP || across < 0 || across > thick
                };
                let mut changed = Topics::NONE;
                if press.moved {
                    match press.what {
                        Held::Widget(_) | Held::Gallery(..) | Held::Group(_) => {
                            let (id, grab) = match &press.what {
                                Held::Group(members) => (&members[0], EditMsg::GrabGroup(press.grab.0, press.grab.1)),
                                Held::Widget(id) => (id, EditMsg::Grab(press.grab.0, press.grab.1)),
                                Held::Gallery(id, variant) => {
                                    (id, EditMsg::GalleryGrab(variant.clone(), press.grab.0, press.grab.1))
                                }
                                Held::Handle(_) => return Topics::NONE,
                            };
                            if !was_moved {
                                self.actions.push(Msg::Edit(grab));
                            }
                            self.actions.push(Msg::Edit(EditMsg::Drag(id.clone(), pos)));
                            let aim = self.release_at(x, y, card.as_ref(), &press.what);
                            if press.aim != Some(aim) {
                                press.aim = Some(aim);
                                self.actions.push(Msg::Edit(EditMsg::Aim(aim)));
                            }
                            let length = if vertical { bar.height() } else { bar.width() } as f32 / scale;
                            let dir = match () {
                                _ if aim != Release::OnBar || across < 0 || across > thick => 0,
                                _ => echo_core::bar_edit::drag::edge_direction(pos, length),
                            };
                            let pause = if self.page_count > 1 { EDGE_PAUSE } else { FRAME };
                            self.edge = match self.edge {
                                Some(e) if e.0 == dir => Some(e),
                                _ => (dir != 0).then(|| (dir, Instant::now() + pause)),
                            };
                        }
                        Held::Handle(end) => {
                            if !was_moved {
                                self.actions.push(Msg::Edit(EditMsg::Resize(true)));
                            }
                            let pct = (self.resized(&press, end, along) * 100.0).round() as u32;
                            if pct != self.config.length_pct {
                                self.config.length_pct = pct;
                                changed = LAYOUT | DATA;
                            }
                        }
                    }
                }
                self.press = Some(press);
                return changed;
            }
        }
        Topics::NONE
    }

    /// A press on a progress line previews the place under the pointer; letting go goes there.
    fn seek_pointer(&mut self, x: i32, under: Option<(Hit<Msg>, Rect)>, kind: MouseKind) {
        let input = match kind {
            MouseKind::Down(MouseButton::Left) => SeekInput::Press,
            MouseKind::Up(MouseButton::Left) => SeekInput::Release,
            MouseKind::Move if self.seek.is_some() => {
                SeekInput::Move { down: self.held && echo_platform::modifiers::primary_button_down() }
            }
            _ => return,
        };
        let scale = self.scale();
        let under = under.and_then(|(h, island)| match h.action {
            Some(Msg::Action(ActionMsg::SeekLine(duration_ms))) => {
                Some(SeekLine { left: island.left as f32 + h.rect.x * scale, width: h.rect.w * scale, duration_ms })
            }
            _ => None,
        });
        let msg = match seek_drag(&mut self.seek, input, under, x as f32) {
            Some(SeekStep::Preview(at)) => ActionMsg::SeekPreview(at),
            Some(SeekStep::Seek(at)) => ActionMsg::Media(MediaCommand::Seek(at)),
            None => return,
        };
        self.actions.push(Msg::Action(msg));
    }

    fn open_edit_menu(&mut self, id: String, group: bool, x: i32, y: i32) {
        let along = if self.bar.vertical {
            (y - self.bar.rect.top) as f32 / self.bar.rect.height().max(1) as f32
        } else {
            (x - self.bar.rect.left) as f32 / self.bar.rect.width().max(1) as f32
        };
        let open = if group { EditMsg::OpenGroupMenu(id, along) } else { EditMsg::OpenMenu(id, along) };
        self.actions.push(Msg::Edit(open));
    }

    /// Whether a playing track's progress is drawn: the clock then follows it.
    pub fn shows_progress(&self, data: &BarData) -> bool {
        (self.panel_open && self.panel_kind == PanelKind::Music)
            || (self.bar.shown && data.actions.progress_drawn.get())
    }

    /// The bar card and the edge thread, in screen pixels.
    fn geometry(&self) -> (Rect, Rect, Rect) {
        let (m, c, dpi) = (&self.monitor, &self.config, self.monitor.dpi);
        let reserve = c.mode == BarMode::Reserve;
        // Our own reservation shrinks the work area, so it cannot be the base of the strip.
        let area = if reserve { self.base_area() } else { m.work };
        let at = if reserve { self.granted.unwrap_or(area) } else { area };
        let spec =
            StripSpec { dock: c.dock, length_pct: c.length_pct, align: c.align, thickness_dip: THICKNESS_DIP, dpi };
        let strip = bar_strip(at, spec);
        let card = geometry::card(strip, c.dock, px(CARD_INSET_DIP, dpi));
        let thread = if reserve { Rect::default() } else { edge_thread(area, strip, c.dock, dpi) };
        (area, card, thread)
    }

    /// Decides what shows and where.
    pub fn arrange(&mut self) {
        let side = screen_side(&SideInput {
            window: if self.fullscreen { WindowKind::Fullscreen } else { WindowKind::None },
            auto_hide: match self.config.mode {
                BarMode::Reserve => AutoHide::Off,
                BarMode::AutoHide => AutoHide::Always,
            },
            window_touches_bar: false,
            revealed: self.visibility.drawn(),
            open: self.panel_open,
            urgent: false,
        });
        if side != self.side {
            info!("screen shows: {side:?}");
            self.side = side;
        }
        let (area, card, thread) = self.geometry();
        let origin = self.monitor.rect;
        // A fullscreen window gets the edge too.
        self.thread = if self.fullscreen { Rect::default() } else { local(thread, origin) };

        let shows = side == Side::Full;
        self.intro |= shows && !self.bar.shown;
        let dpi = self.monitor.dpi;
        let at_click = matches!(self.panel_kind, PanelKind::SystemLoad | PanelKind::Network)
            || (self.panel_kind == PanelKind::Quick && self.radio_page.is_some());
        let anchor = if at_click && self.menu_anchor.is_some() {
            self.menu_anchor.map(|(x, y)| (origin.left + x, origin.top + y))
        } else if let PanelKind::BarMenu(of, update) = self.panel_kind {
            // As the old bar: the menu's left edge is 16 px left of the click.
            let right = if self.bar.vertical { 0 } else { px(view::bar_menu_size(of, update).0 / 2 - 16, dpi) };
            self.menu_anchor.map(|(x, y)| (origin.left + x + right, origin.top + y))
        } else if self.panel_kind == PanelKind::Player {
            let at = self.music_at.map(|r| super::bar_tray::to_px(r, (card.left, card.top), self.scale()));
            at.map(|r| ((r.left + r.right) / 2, (r.top + r.bottom) / 2))
        } else {
            self.bar
                .session
                .frame()
                .hits
                .iter()
                .find(|h| match popup_button(self.panel_kind) {
                    Some(i) => h.action == Some(Msg::Activate(i)),
                    None if self.panel_kind == PanelKind::Card => matches!(h.action, Some(Msg::Card(_))),
                    None if self.panel_kind == PanelKind::Update => {
                        matches!(h.action, Some(Msg::Open(PanelKind::Echo) | Msg::Card(CardMsg::Open)))
                    }
                    None => {
                        h.action == Some(Msg::Open(self.panel_kind))
                            || (self.panel_kind == PanelKind::Quick
                                && self.radio_page.is_some_and(|v| h.action == Some(Msg::RadioPage(v))))
                    }
                })
                .map(|h| h.rect.center())
                .map(|p| (card.left + (p.x * self.scale()) as i32, card.top + (p.y * self.scale()) as i32))
        }
        .unwrap_or(((card.left + card.right) / 2, (card.top + card.bottom) / 2));
        let dips = |v: i32| (v as f32 / self.scale()) as i32;
        let dip = match self.panel_kind {
            PanelKind::Card
            | PanelKind::Quick
            | PanelKind::Keyboard
            | PanelKind::Tray
            | PanelKind::App(_)
            | PanelKind::AppMenu(_) => self.popup_dip,
            PanelKind::Gallery => {
                let (w, h) = super::gallery_view::SIZE_DIP;
                (w.min(dips(area.width()) - 16), h.min(dips(area.height()) - 72))
            }
            PanelKind::Aliases | PanelKind::Recorder => {
                let (w, h) = self.popup_dip;
                (w.min(dips(area.width()) - 16), h.min(dips(area.height()) - 72))
            }
            PanelKind::BarMenu(of, update) => view::bar_menu_size(of, update),
            k if super::popups::is_popup(k) => {
                let (w, h) = self.popup_dip;
                (w.min(dips(area.width()) - 16), h.min(dips(area.height()) - 72))
            }
            PanelKind::Volume => view::VOLUME_SIZE_DIP,
            _ => PANEL_SIZE_DIP,
        };
        let size = (px(dip.0, dpi), px(dip.1, dpi));
        let panel = geometry::panel(card, area, anchor, size, self.config.dock, px(PANEL_GAP_DIP, dpi));
        let panel_shown = self.panel_open && matches!(side, Side::Full | Side::PanelOnly);
        let styled = matches!(self.panel_kind, PanelKind::BarMenu { .. }) || super::popups::is_popup(self.panel_kind);
        let panel_radius = if styled { super::popups::RADIUS } else { PANEL_RADIUS };
        if let Err(e) = self
            .bar
            .place(local(card, origin), shows, BAR_RADIUS)
            .and_then(|()| self.panel.place(local(panel, origin), panel_shown, panel_radius))
        {
            warn!("cannot place the islands: {e}");
        }
        if !self.panel_open {
            match self.panel.release() {
                Ok(freed) => self.released |= freed,
                Err(e) => warn!("cannot free the popup's picture: {e}"),
            }
        }
    }

    pub fn paint(&mut self, cx: &mut Context<'_>, kind: IslandKind) -> Result<()> {
        let scale = self.scale();
        match kind {
            IslandKind::Bar => {
                cx.data.actions.open = (self.panel_open && self.panel.shown).then_some(self.panel_kind);
                self.pinned_count = cx.data.apps.iter().take_while(|a| a.pinned).count();
                let vertical = matches!(self.config.dock, Dock::Left | Dock::Right);
                let scroll = self.scroll;
                if let Some(slide) = self.slide {
                    let size = echo_gfx::metrics::surface_px(
                        self.bar.rect.width() as f32 / scale,
                        self.bar.rect.height() as f32 / scale,
                        scale,
                    );
                    let same = self.bar.surface.as_ref().is_some_and(|s| s.size_px() == size && !s.is_stale(cx.gfx));
                    if !self.bar.shown || !same {
                        self.slide = None;
                    } else if slide.since.is_some() {
                        // The pictures are moving; whatever changed shows when they stop.
                        return Ok(());
                    } else {
                        let to = self.page;
                        self.bar.slide(cx, scale, (slide.from, to), |ui, at| {
                            view::bar(ui, cx.data, vertical, scroll, at);
                        })?;
                        self.slide = Some(Slide { since: Some(Instant::now()), ..slide });
                        return Ok(());
                    }
                }
                let pos = self.page as f32;
                let mut extent = None;
                let result = self.bar.paint(cx, scale, |ui, data| {
                    extent = Some(view::bar(ui, data, vertical, scroll, pos));
                    false
                });
                self.music_at = cx.data.actions.music_at.take();
                self.update = cx.data.pill.update_available;
                // A hidden bar skips the view closure, so keep the page and scroll where they are.
                if let Some((page_count, max_scroll)) = extent {
                    self.max_scroll = max_scroll;
                    self.scroll = self.scroll.min(f64::from(max_scroll));
                    self.page_count = page_count;
                    self.page = self.page.min(page_count - 1);

                    let length = if vertical { self.bar.rect.height() } else { self.bar.rect.width() } as f32 / scale;
                    let (lead, tail) = super::bar_layout_view::insets(cx.data.edit.is_some());
                    let room = (length - lead - tail).max(0.0);
                    let mut content = super::bar_layout_view::content(cx.data, vertical, length);
                    let current = place::place(&cx.data.layout, content, room);
                    content.app_slot = None;
                    let resting = place::place(&cx.data.layout, content, room);
                    let pages = place::screens(&cx.data.layout.entries).len();
                    let scrolled = |max_s: f32| {
                        if self.page + 1 == pages {
                            (self.scroll as f32).min(max_s)
                        } else {
                            0.0
                        }
                    };
                    let cur_shift = lead - scrolled(current.last_scroll);
                    let rest_shift = lead - scrolled(resting.last_scroll);
                    let pinned_entry = cx.data.layout.entries.iter().position(|e| e.id == "pinned");
                    self.pinned_span = pinned_entry.and_then(|ei| {
                        let mut lo = f32::MAX;
                        let mut hi = f32::MIN;
                        for item in current.items.iter().filter(|i| i.page == self.page && i.unit.entry == ei) {
                            lo = lo.min(item.x + cur_shift);
                            hi = hi.max(item.x + cur_shift + item.unit.width);
                        }
                        (lo < hi).then(|| (lo.max(lead), hi.min(lead + room))).filter(|(a, b)| a < b)
                    });
                    self.resting_pinned_slots = resting
                        .items
                        .iter()
                        .filter(|i| i.page == self.page)
                        .filter_map(|item| match item.unit.part {
                            Part::App(i) if i < self.pinned_count => {
                                let a = item.x + rest_shift;
                                Some((i, a, a + item.unit.width))
                            }
                            _ => None,
                        })
                        .collect();
                }
                self.motion = cx.data.actions.motion.resolve(echo_gfx::motion_prefs().reduced);
                result.and_then(|()| self.hop(cx.data)).and_then(|()| self.slide_in()).and_then(|()| {
                    if std::mem::take(&mut self.wiggle_bell_due) && self.bar.shown {
                        if let Some(layers) = &self.bar.layers {
                            layers.wiggle_bell(&self.bar.visual.Compositor()?, echo_gfx::motion_prefs().reduced)?;
                        }
                    }
                    Ok(())
                })
            }
            IslandKind::Panel => {
                let kind = self.panel_kind;
                self.panel.scrolls = kind == PanelKind::Gallery;
                self.panel.pages = kind == PanelKind::Quick;
                self.panel.paint(cx, scale, |ui, data| view::panel_mut(ui, data, kind))
            }
            IslandKind::Notif => self.notif.paint(cx, cx.data.notifications.active.as_ref(), scale),
        }
    }

    /// Shows or hides the hover tooltip of the bar; run after painting, so the record is current.
    pub fn sync_tooltip(&mut self, gfx: &Gfx, theme: &Theme, now_ms: u32) {
        let tick = |session: &mut Session<Msg>, allowed: bool| -> Option<String> {
            let hover = session.interaction.hovered().filter(|_| allowed).and_then(|id| session.frame().hit(id));
            let hover = hover.and_then(|h| h.tooltip.clone().map(|text| (h.id, h.rect, text)));
            let hover = hover.as_ref().map(|(id, rect, text)| (*id, *rect, text.as_str()));
            session.tooltip.tick(hover, false, u64::from(now_ms));
            session.tooltip.visible().map(|(_, text)| text.to_string())
        };
        let bar_allowed = self.bar.shown && !self.editing && !self.is_preview_open();
        let panel_allowed = self.panel.shown && !self.editing;
        let panel_tip = tick(&mut self.panel.session, panel_allowed);
        let bar_tip = tick(&mut self.bar.session, bar_allowed);
        let scale = self.scale();
        let root = self._target.root();
        let shown = match panel_tip.or(bar_tip) {
            Some(text) => {
                let at = (self.pointer_at.0 as f32, self.pointer_at.1 as f32);
                let area = (0.0, 0.0, self.monitor.rect.width() as f32, self.monitor.rect.height() as f32);
                let top = self.config.dock == Dock::Top;
                let place = |size| bar_tooltip::place(at, size, area, top, scale);
                self.tip.show(gfx, root, (theme.kind, scale), &text, place)
            }
            None => self.tip.hide(root),
        };
        if let Err(e) = shown {
            warn!("bar tooltip: {e}");
        }
    }

    pub fn repaint_lost(&mut self, gfx: &Gfx) {
        // The next pass draws the tooltip again.
        if let Err(e) = self.tip.hide(self._target.root()) {
            warn!("bar tooltip: {e}");
        }
        if let Some(Err(e)) = self.bar.layers.as_mut().map(|l| l.repaint_lost(gfx)) {
            warn!("cannot repaint the icons after a device loss: {e}");
        }
        if let Err(e) = self.notif.on_devices_changed(gfx) {
            warn!("cannot repaint the notification card after a device loss: {e}");
        }
        for island in [&mut self.bar, &mut self.panel] {
            let _ = island.glass.on_devices_changed(gfx);
            // The next paint draws it all again.
            island.surface = None;
            // Its shapes and sheets are rebuilt with it.
            if let Err(e) = island.drop_pager() {
                warn!("quick pages: {e}");
            }
        }
    }

    /// Cuts the input window to the current islands and the edge thread.
    pub fn update_region(&mut self, data: &BarData) {
        self.sync_previews(data);
        let whole = |i: &Island| i.shown.then_some(i.rect);
        let mut rects = input_region(whole(&self.bar), whole(&self.panel), self.thread);
        if self.notif.shown && !self.notif.closing && !self.notif.rect.is_empty() {
            rects.push(self.notif.rect);
        }
        if rects != self.region {
            self.overlay.set_input_region(&rects);
            self.region = rects;
        }
    }

    /// Frames are still coming: a slide, a drag or a list scrolling on.
    fn moving(&self, data: &BarData) -> bool {
        self.held
            || self.slide.is_some()
            || matches!(self.visibility.phase(), Phase::Hiding | Phase::Revealing)
            || (self.aliases_open() && data.actions.aliases_panel.is_scrolling())
            || (self.tool_popup() == Some(PanelKind::Calendar) && data.calendar.scroll.is_moving())
            || (self.tool_popup() == Some(PanelKind::IpCalc) && data.tools.ip_ui.is_scrolling())
            || (self.tool_popup() == Some(PanelKind::Notifications) && data.notifications.scroll.is_moving())
            || (self.tool_popup() == Some(PanelKind::Downloads) && data.tools.downloads_scroll.is_moving())
            || (self.tool_popup() == Some(PanelKind::Update) && data.update.is_scrolling())
    }

    /// Tells screen readers about the bar and its popup (both live in the input window). Called
    /// on every pass of the loop, so that the pass after a motion catches up.
    pub fn publish_a11y(&mut self, data: &BarData) {
        if std::mem::take(&mut self.bar.repainted)
            | std::mem::take(&mut self.panel.repainted)
            | std::mem::take(&mut self.notif.repainted)
        {
            self.a11y.drawn();
        }
        let moving = self.moving(data);
        if !self.a11y.build(moving) {
            return;
        }
        let scale = self.scale();
        let keyboard = self.overlay.has_keyboard();
        let part = |island: &Island| {
            let at = Point::new(island.rect.left as f32 / scale, island.rect.top as f32 / scale);
            (island.shown && !island.rect.is_empty()).then_some(at)
        };
        let bar = part(&self.bar).map(|at| (&self.bar.session, at));
        let panel = part(&self.panel).map(|at| (&self.panel.session, at, self.panel_kind));
        let notif = (self.notif.shown && !self.notif.closing && !self.notif.rect.is_empty()).then(|| {
            (&self.notif.session, Point::new(self.notif.rect.left as f32 / scale, self.notif.rect.top as f32 / scale))
        });
        let size = (self.monitor.rect.width() as f32 / scale, self.monitor.rect.height() as f32 / scale);
        let tree = super::uia_surfaces::bar_tree(data, bar, panel, notif, keyboard, size);
        let how = super::uia::Behaviour { leave: true, focus_fields: true, ..Default::default() };
        super::uia::publish_tree(self.overlay.input_window(), tree, scale, how);
    }

    pub fn mouse(&mut self, x: i32, y: i32, kind: MouseKind, now_ms: u32) -> Topics {
        let mut changed = Topics::NONE;
        let pointer = match kind {
            MouseKind::Leave => None,
            _ => Some((x, y)),
        };
        self.pointer_on_window = pointer.is_some();
        self.pointer_at = pointer.unwrap_or(self.pointer_at);
        match kind {
            MouseKind::Down(MouseButton::Left) => self.held = true,
            MouseKind::Up(MouseButton::Left) => self.held = false,
            _ => {}
        }
        if let Err(e) = self.feel(pointer, kind) {
            warn!("bar motion: {e}");
        }
        let scale = self.scale();
        let under = |i: &Island| pointer.filter(|&(x, y)| i.shown && i.rect.contains(x, y)).is_some();
        let under_notif =
            pointer.is_some_and(|(x, y)| self.notif.shown && !self.notif.closing && self.notif.rect.contains(x, y));
        // The pressed island keeps the pointer until release, as the capture does.
        let target = self.captured.or_else(|| {
            if under(&self.panel) {
                Some(IslandKind::Panel)
            } else if under_notif {
                Some(IslandKind::Notif)
            } else if under(&self.bar) {
                Some(IslandKind::Bar)
            } else {
                None
            }
        });
        match kind {
            MouseKind::Down(_) => self.captured = target,
            MouseKind::Up(_) => self.captured = None,
            _ => {}
        }

        let mut actions = Vec::new();
        let hit = |island: &Island| {
            let p = Point::new((x - island.rect.left) as f32 / scale, (y - island.rect.top) as f32 / scale);
            island
                .session
                .frame()
                .hits
                .iter()
                .rev()
                .find(|h| h.rect.contains(p) && h.clip.is_none_or(|c| c.contains(p)))
                .cloned()
        };
        if let MouseKind::Wheel(delta) = kind {
            if target == Some(IslandKind::Bar) {
                if !self.editing && hit(&self.bar).is_some_and(|h| h.action == Some(Msg::Open(PanelKind::Volume))) {
                    actions.push(Msg::VolumeStep(delta / 120 * 2));
                } else {
                    // One wheel notch is the 100 px a browser would report.
                    let px = -(delta as f32) * 100.0 / 120.0;
                    changed |= self.wheel_along(px, u64::from(now_ms));
                }
            }
        }
        if let MouseKind::Wheel(delta) = kind {
            if target == Some(IslandKind::Panel) && self.panel_kind == PanelKind::Quick {
                let y = (y - self.panel.rect.top) as f32 / scale;
                let msg = super::quick_view::QuickMsg::Wheel { delta, y, at: u64::from(now_ms) };
                self.actions.push(Msg::Quick(msg));
            }
        }
        if let MouseKind::Wheel(delta) = kind {
            if target == Some(IslandKind::Panel) && self.panel_kind == PanelKind::Projects {
                let y = (y - self.panel.rect.top) as f32 / scale;
                let notches = -(delta as f32) / 120.0;
                self.actions.push(Msg::Tool(super::bar_tools::ToolMsg::ProjectsWheel { notches, y }));
            }
        }
        if let MouseKind::Wheel(delta) = kind {
            if target == Some(IslandKind::Panel) && self.panel_kind == PanelKind::Player {
                self.actions.push(Msg::Player(PlayerMsg::Wheel(-(delta as f32) / 120.0)));
            }
        }
        if target == Some(IslandKind::Panel)
            && matches!(self.panel_kind, PanelKind::Volume | PanelKind::Quick)
            && self.held
        {
            if let Some(h) = hit(&self.panel).filter(|h| h.role == echo_ui::Role::Slider) {
                let point = (x - self.panel.rect.left) as f32 / scale;
                let value = ((point - h.rect.x - 7.0) / (h.rect.w - 14.0) * 100.0).clamp(0.0, 100.0).round() as u8;
                if self.panel_kind == PanelKind::Volume {
                    actions.push(Msg::SetVolume(value));
                } else {
                    actions.push(Msg::Quick(super::quick_view::QuickMsg::Drag(h.name.clone(), value)));
                }
            }
        }
        if target == Some(IslandKind::Panel) && self.panel_kind == PanelKind::Password && self.held {
            if let Some(h) = hit(&self.panel).filter(|h| h.role == echo_ui::Role::Slider) {
                let point = (x - self.panel.rect.left) as f32 / scale;
                actions.extend(super::popups::slider_msg(&h.name, (point - h.rect.x - 7.0) / (h.rect.w - 14.0)));
            }
        }
        if kind == MouseKind::Up(MouseButton::Left) {
            if self.quick_open() {
                self.actions.push(Msg::Quick(super::quick_view::QuickMsg::DragEnd));
            } else if self.panel_open && self.panel_kind == PanelKind::Volume {
                self.actions.push(Msg::VolumeDragEnd);
            }
        }
        let line = match target {
            Some(IslandKind::Bar) if !self.editing => hit(&self.bar).map(|h| (h, self.bar.rect)),
            Some(IslandKind::Panel) if self.panel_kind == PanelKind::Music => {
                hit(&self.panel).map(|h| (h, self.panel.rect))
            }
            _ => None,
        };
        self.seek_pointer(x, line, kind);
        let gallery_dragged = self.press.as_ref().is_some_and(|p| p.moved && matches!(p.what, Held::Gallery(..)));
        let under_bar = (target == Some(IslandKind::Bar)).then(|| hit(&self.bar)).flatten().and_then(|h| h.action);
        if self.editing {
            let card = under(&self.panel).then(|| hit(&self.panel)).flatten().and_then(|h| h.action);
            changed |= self.edit_pointer(x, y, kind, under_bar.clone(), card);
        }
        let button = match under_bar {
            Some(Msg::Activate(i)) if !self.editing => Some(i),
            _ => None,
        };
        if matches!(kind, MouseKind::Down(_)) && self.is_menu_open() && target != Some(IslandKind::Panel) {
            let open_btn = match self.panel_kind {
                PanelKind::AppMenu(i) => Some(i),
                _ => None,
            };
            if kind == MouseKind::Down(MouseButton::Right)
                && target == Some(IslandKind::Bar)
                && (button == open_btn || button.is_none())
            {
                self.suppress_menu_up = true;
            }
            self.close_panel();
            changed |= PANEL;
        }
        let at = (x as f32 / scale, y as f32 / scale);
        let mut dragged = false;
        match kind {
            MouseKind::Down(MouseButton::Left) => {
                let pinned = button.is_some_and(|i| i < self.pinned_count);
                self.apps.press(button, pinned, at);
            }
            MouseKind::Up(MouseButton::Left) => {
                if let Some((from, drop)) = self.apps.release() {
                    dragged = true;
                    self.actions.push(Msg::AppDrag(None));
                    match drop {
                        bar_apps::PinnedDrop::Reorder { to, .. } => self.actions.push(Msg::Reorder { from, to }),
                        bar_apps::PinnedDrop::Unpin => self.actions.push(Msg::Unpin(from)),
                        bar_apps::PinnedDrop::None => {}
                    }
                }
            }
            MouseKind::Up(MouseButton::Middle) => {
                if target == Some(IslandKind::Notif) {
                    self.actions.push(Msg::Notif(super::popups::NotifMsg::DismissPill));
                } else if let Some(i) = button {
                    self.actions.push(Msg::MiddleClick(i));
                }
            }
            MouseKind::Move => {
                let slots = if self.apps.has_pinned_drag() { self.pinned_slots() } else { Vec::new() };
                let bar_pos = ((x - self.bar.rect.left) as f32 / scale, (y - self.bar.rect.top) as f32 / scale);
                let bar_size = (self.bar.rect.width() as f32 / scale, self.bar.rect.height() as f32 / scale);
                if let Some(gap) = self.apps.moved(at, &slots, bar_pos, bar_size, self.bar.vertical) {
                    let slot = gap.map(|(from, to)| AppSlot::Move { from, to });
                    self.actions.push(Msg::AppDrag(slot));
                }
            }
            _ => {}
        }
        let over = match button {
            Some(i) => Over::Button(i),
            None if pointer.is_some() && target == Some(IslandKind::Panel) && under(&self.panel) => Over::Popup,
            None => Over::Away,
        };
        if matches!(kind, MouseKind::Move | MouseKind::Leave) {
            self.apps.pointer(over, self.panel_kind, self.panel_open, u64::from(now_ms));
        }
        if self.bar_menu_open()
            && target != Some(IslandKind::Panel)
            && matches!(kind, MouseKind::Down(MouseButton::Left | MouseButton::Middle))
        {
            self.close_panel();
            changed |= PANEL;
        }
        if kind == MouseKind::Up(MouseButton::Right) && target == Some(IslandKind::Notif) {
            self.actions.push(Msg::Notif(super::popups::NotifMsg::DismissPill));
        }
        if kind == MouseKind::Up(MouseButton::Right) && target == Some(IslandKind::Bar) {
            let suppressed = std::mem::take(&mut self.suppress_menu_up);
            let at = Point::new((x - self.bar.rect.left) as f32 / scale, (y - self.bar.rect.top) as f32 / scale);
            let over_music = self.music_at.is_some_and(|r| r.contains(at));
            let under = hit(&self.bar).and_then(|h| h.action);
            match under.clone() {
                Some(Msg::Open(PanelKind::Echo) | Msg::OpenChat | Msg::PillVoice | Msg::OpenUpdate | Msg::Card(_))
                    if !self.editing =>
                {
                    self.panel_open = !self.panel_open || self.panel_kind != PanelKind::Echo;
                    self.panel_kind = PanelKind::Echo;
                    changed |= PANEL;
                }
                Some(Msg::Activate(i)) if !self.editing && !suppressed => {
                    self.apps.hover.cancel();
                    self.apps.key.clear();
                    self.panel_kind = PanelKind::AppMenu(i);
                    self.panel_open = true;
                    self.actions.push(Msg::AppMenu(i));
                    changed |= PANEL;
                }
                _ if suppressed => {}
                Some(Msg::Edit(EditMsg::Select(id))) => self.open_edit_menu(id, false, x, y),
                Some(Msg::Edit(EditMsg::SelectGroup(m))) if !m.is_empty() => {
                    self.open_edit_menu(m[0].clone(), true, x, y)
                }
                _ if !self.editing => {
                    self.apps.hover.cancel();
                    self.menu_anchor = Some((x, y));
                    let of = match under {
                        _ if over_music => MenuOf::Music,
                        // Only the speed test widget opens it from the bar.
                        Some(Msg::Open(PanelKind::Network)) => MenuOf::SpeedTest,
                        _ => MenuOf::Bar,
                    };
                    if of == MenuOf::SpeedTest && self.network_open() {
                        super::speedtest::app().leave_popup();
                    }
                    self.panel_kind = PanelKind::BarMenu(of, self.update);
                    self.panel_open = true;
                    changed |= PANEL;
                }
                _ => self.actions.push(Msg::Edit(EditMsg::Toggle)),
            }
        }
        // A press on tiles that are still sliding in would hit what is not there yet.
        let too_soon = matches!(kind, MouseKind::Down(MouseButton::Left))
            && target == Some(IslandKind::Panel)
            && self.panel.pager.as_ref().is_some_and(|layer| {
                let at =
                    Point::new((x - self.panel.rect.left) as f32 / scale, (y - self.panel.rect.top) as f32 / scale);
                layer.blocks(at)
            });
        for island in [&mut self.bar, &mut self.panel] {
            let is_target = Some(island.kind) == target;
            if !is_target && !island.pointer_inside {
                continue;
            }
            let point = pointer
                .filter(|_| is_target)
                .map(|(x, y)| Point::new((x - island.rect.left) as f32 / scale, (y - island.rect.top) as f32 / scale));
            island.pointer_inside = point.is_some();
            let gallery = island.kind == IslandKind::Panel && self.panel_kind == PanelKind::Gallery;
            island.hover = point.filter(|_| gallery);
            let mut input = Input::default().with_pointer(point).at_time(u64::from(now_ms));
            let button = |b| match b {
                MouseButton::Left => Button::Left,
                MouseButton::Middle => Button::Middle,
                MouseButton::Right => Button::Right,
            };
            input = match kind {
                MouseKind::Down(b) if is_target && !too_soon => input.press(button(b)),
                MouseKind::Up(b) if is_target => input.release(button(b)),
                MouseKind::Wheel(d) if is_target => {
                    // Windows: wheel up is positive; views: positive scrolls down.
                    let wy = -(d as f32) / 120.0;
                    input.with_wheel(0.0, wy)
                }
                _ => input,
            };
            if self.held && !matches!(kind, MouseKind::Down(MouseButton::Left)) {
                input = input.hold(Button::Left);
            }
            actions.extend(island.input(&input, &mut changed));
        }
        if (self.notif.shown && !self.notif.closing) || self.notif.pointer_inside {
            let is_target = target == Some(IslandKind::Notif);
            if is_target || self.notif.pointer_inside {
                let point = pointer.filter(|_| is_target).map(|(x, y)| {
                    Point::new((x - self.notif.rect.left) as f32 / scale, (y - self.notif.rect.top) as f32 / scale)
                });
                self.notif.pointer_inside = point.is_some();
                let mut input = Input::default().with_pointer(point).at_time(u64::from(now_ms));
                let button = |b| match b {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Right => Button::Right,
                };
                input = match kind {
                    MouseKind::Down(b) if is_target => input.press(button(b)),
                    MouseKind::Up(b) if is_target => input.release(button(b)),
                    _ => input,
                };
                if self.held && !matches!(kind, MouseKind::Down(MouseButton::Left)) {
                    input = input.hold(Button::Left);
                }
                actions.extend(self.notif.input(&input, &mut changed, NOTIF_INPUT));
            }
        }
        if let MouseKind::Wheel(d) = kind {
            if self.editing && self.panel_kind == PanelKind::Gallery && target == Some(IslandKind::Panel) {
                self.actions.push(Msg::Edit(EditMsg::Scroll(-(d as f32) / 120.0)));
            }
        }
        // The program's own menu: a right click on its icon in the tray popup.
        if kind == MouseKind::Up(MouseButton::Right)
            && target == Some(IslandKind::Panel)
            && self.panel_kind == PanelKind::Tray
        {
            if let Some(Msg::Tray(index)) = hit(&self.panel).and_then(|h| h.action) {
                let at = self.tray_icon_rect(index, x, y);
                // The program's menu takes the focus; the popup stays under it.
                self.tray_menu = true;
                self.actions.push(Msg::TrayClick { index, at, right: true });
            }
        }
        for action in actions {
            if gallery_dragged && matches!(action, Msg::Edit(EditMsg::Tile(..))) {
                continue;
            }
            // A drag that ends where it began is not a click.
            if dragged && matches!(action, Msg::Activate(_)) {
                continue;
            }
            if self.editing && !matches!(action, Msg::Edit(_) | Msg::Notif(_)) {
                continue;
            }
            let action = match action {
                Msg::Edit(EditMsg::Tile(_, _, click)) => Msg::Edit(*click),
                other => other,
            };
            match action {
                // The screen chips only switch what is shown.
                Msg::Edit(EditMsg::ToScreen(ref id, page)) if id.is_empty() => {
                    self.go_to(page);
                    changed |= DATA;
                    self.actions.push(action);
                }
                Msg::Edit(EditMsg::Add { id, variant, .. }) => {
                    self.actions.push(Msg::Edit(EditMsg::Add { id, variant, screen: self.page }));
                }
                // The bar holds the keyboard while the gallery is open (see `App::sync_quick`).
                Msg::Edit(EditMsg::FocusSearch) => {}
                Msg::Edit(EditMsg::Handle(_)) => {}
                Msg::Edit(_) => self.actions.push(action),
                Msg::Open(PanelKind::Echo) => {
                    let at = (x - self.bar.rect.left) as f32 / scale;
                    self.actions.push(Msg::PillClick(at.round() as i32));
                }
                Msg::RadioPage(view) => {
                    self.panel_open =
                        !self.panel_open || self.panel_kind != PanelKind::Quick || self.radio_page != Some(view);
                    self.radio_page = Some(view);
                    self.menu_anchor = Some((x, y));
                    self.panel_kind = PanelKind::Quick;
                    self.actions.push(Msg::RadioPage(view));
                    changed |= PANEL;
                }
                Msg::Tool(super::bar_tools::ToolMsg::Close) => {
                    self.close_panel();
                    changed |= PANEL;
                }
                Msg::Tool(_) => self.actions.push(action),
                // A seek line's marker; the drag itself is handled by `seek_pointer`.
                Msg::Action(ActionMsg::SeekLine(_)) => {}
                Msg::Player(PlayerMsg::Close) => {
                    self.close_panel();
                    changed |= PANEL;
                }
                Msg::Weather(super::popups::weather::WeatherMsg::Forecast(forecast)) => {
                    self.panel_open =
                        !self.panel_open || self.panel_kind != PanelKind::Weather || self.weather_forecast != forecast;
                    self.panel_kind = PanelKind::Weather;
                    self.weather_forecast = forecast;
                    self.radio_page = None;
                    self.menu_anchor = Some((x, y));
                    self.actions.push(action);
                    changed |= PANEL;
                }
                Msg::Weather(_) | Msg::Player(_) => self.actions.push(action),
                Msg::Quota(super::quota_view::QuotaMsg::Close) => {
                    self.close_panel();
                    changed |= PANEL;
                }
                Msg::Quota(_) | Msg::Speed(_) => self.actions.push(action),
                Msg::Notif(super::popups::NotifMsg::Close) => {
                    self.close_panel();
                    changed |= PANEL;
                }
                Msg::Notif(_) => {
                    if matches!(action, Msg::Notif(super::popups::NotifMsg::ClearAll)) {
                        changed |= PANEL;
                    }
                    self.actions.push(action);
                }
                Msg::Open(kind) => {
                    self.radio_page = None;
                    self.panel_open = !self.panel_open
                        || self.panel_kind != kind
                        || (kind == PanelKind::Weather && self.weather_forecast != echo_core::weather::Forecast::Now);
                    self.panel_kind = kind;
                    if kind == PanelKind::Weather {
                        self.weather_forecast = echo_core::weather::Forecast::Now;
                    }
                    info!("panel open: {}", self.panel_open);
                    // Several chips open it: it comes up at the one clicked.
                    if kind == PanelKind::SystemLoad {
                        self.menu_anchor = Some((x, y));
                    }
                    if kind == PanelKind::Network && target == Some(IslandKind::Bar) {
                        // The widget: the popup stands at it, and folds back into it.
                        self.menu_anchor = None;
                        if !self.panel_open {
                            super::speedtest::app().leave_popup();
                        }
                    }
                    changed |= PANEL;
                    // The list is read again each time it opens.
                    let fresh = matches!(kind, PanelKind::Aliases | PanelKind::Quick | PanelKind::Tray)
                        || super::popups::is_popup(kind);
                    if fresh && self.panel_open {
                        self.actions.push(action);
                    }
                }
                Msg::Tray(index) => {
                    let at = self.tray_icon_rect(index, x, y);
                    self.actions.push(Msg::TrayClick { index, at, right: false });
                    self.panel_open = false;
                    changed |= PANEL;
                }
                Msg::TrayMenu(_) => {
                    self.close_panel();
                    changed |= PANEL;
                    self.actions.push(action);
                }
                Msg::BarMenu(item) => {
                    self.close_panel();
                    changed |= PANEL;
                    self.actions.push(Msg::BarMenu(item));
                }
                Msg::PasswordPopup(super::popups::PasswordMsg::Close) => {
                    self.close_panel();
                    changed |= PANEL;
                }
                Msg::Update(super::popups::update::UpdateMsg::Close) => {
                    self.close_panel();
                    changed |= PANEL;
                }
                Msg::Calendar(_)
                | Msg::OpenUpdate
                | Msg::Update(_)
                | Msg::PasswordPopup(_)
                | Msg::AskChat(_)
                | Msg::TrayClick { .. }
                | Msg::Layout(_)
                | Msg::OpenChat
                | Msg::OpenSettings
                | Msg::OpenPowerSettings
                | Msg::Clipboard { .. }
                | Msg::Spotlight
                | Msg::Card(_)
                | Msg::PillClick(_)
                | Msg::PillVoice
                | Msg::AppMenu(_)
                | Msg::MenuItem(_)
                | Msg::CloseWindow(_)
                | Msg::MiddleClick(_)
                | Msg::Reorder { .. }
                | Msg::AppDrag(_)
                | Msg::Unpin(_)
                | Msg::Activate(_)
                | Msg::Window(_)
                | Msg::SetVolume(_)
                | Msg::VolumeDragEnd
                | Msg::ToggleMute
                | Msg::VolumeStep(_)
                | Msg::Action(_)
                | Msg::Quick(_) => self.actions.push(action),
            }
        }
        self.sync_captures();
        changed | self.poll_reveal(now_ms)
    }

    /// Advances auto-hide; marks a layout change when the bar comes out or goes.
    pub fn poll_reveal(&mut self, now_ms: u32) -> Topics {
        if self.config.mode == BarMode::Reserve {
            return Topics::NONE;
        }
        let Some(pointer) = self.overlay.pointer() else { return Topics::NONE };
        let before = self.reveal.revealed();
        let (_, card, thread) = self.geometry();
        let origin = self.monitor.rect;
        let after = self.reveal.update(
            now_ms,
            pointer,
            local(thread, origin),
            local(card, origin),
            self.panel_open || self.held_up,
            self.fullscreen,
        );
        if before == after {
            Topics::NONE
        } else {
            LAYOUT
        }
    }

    /// When the reveal state needs a look even without a mouse message.
    pub fn next_poll(&self, now_ms: u32) -> Option<Duration> {
        let hover = self.apps.hover.wait(u64::from(now_ms)).map(Duration::from_millis);
        let slide = self.slide.and_then(|s| s.since);
        let slide = slide.map(|s| SLIDE.saturating_sub(s.elapsed()).max(Duration::from_millis(1)));
        let edge = self.edge.map(|e| e.1.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
        // One wake to show the tooltip and one to take it away.
        let tip = [self.bar.session.tooltip.next_deadline(), self.panel.session.tooltip.next_deadline()]
            .into_iter()
            .flatten()
            .min();
        let tip = tip.map(|at| Duration::from_millis(at.saturating_sub(u64::from(now_ms)).max(1)));
        let hide = self.visibility.left_ms(now_ms).map(|ms| Duration::from_millis(u64::from(ms.max(1))));
        let notif_close = self.notif.close_wait();
        [hover, self.next_reveal_poll(now_ms), slide, edge, tip, hide, notif_close].into_iter().flatten().min()
    }

    fn next_reveal_poll(&self, now_ms: u32) -> Option<Duration> {
        if let Some(at) = self.reveal.next_deadline_ms() {
            return Some(Duration::from_millis(u64::from(at.saturating_sub(now_ms).max(1))));
        }
        // Around the bar nothing sends messages, so a revealed one is polled for the pointer leaving.
        let watch = self.config.mode == BarMode::AutoHide
            && !self.panel_open
            && !self.pointer_on_window
            && (self.reveal.revealed() || self.pointer_over());
        watch.then_some(LEAVE_POLL)
    }

    pub fn shows_clock(&self) -> bool {
        self.bar.shown
    }

    pub fn has_frame(&self) -> bool {
        self.bar.surface.is_some()
    }
}

/// Calls `done` once the compositor has committed what was changed so far.
pub fn on_commit(gfx: &Gfx, done: impl FnOnce() + Send + 'static) -> Result<()> {
    gfx.compositor().RequestCommitAsync()?.when(move |_| done())
}

#[cfg(test)]
mod pill_tests;
