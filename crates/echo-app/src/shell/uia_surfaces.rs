//! What screen readers get for the bar, the pill and Spotlight: the painted frames, with the
//! names and states a picture says without words. Views and hit testing are left as they are.

use echo_core::{
    a11y_names, bar_faces,
    i18n::{self, tr},
    pill::pill_state,
    pill_input::Item,
    quick::Command,
    voice,
};
use echo_ui::{A11yNode, A11yTree, Frame, Hit, Point, Rect, Role, Session, WidgetId};

use super::{
    pill_view,
    quick_view::{QuickMsg, View},
    spotlight,
    view::{self, BarData, Msg, PanelKind},
    widgets,
};

/// One picture of a window.
struct Part {
    frame: Frame<()>,
    /// Where it lies in the window, logical px.
    at: Point,
    /// A container around it.
    group: Option<(Role, String)>,
}

fn node(id: u64, role: Role, name: String, rect: Rect) -> A11yNode {
    A11yNode {
        id: WidgetId(id),
        parent: None,
        role,
        name,
        value: None,
        rect,
        focusable: false,
        enabled: true,
        checked: None,
        selected: false,
        expanded: None,
        range: None,
        password: false,
    }
}

// Ids of the nodes added here; widget ids are hashes and do not come near them.
const GROUP: u64 = 0xE0C0_0001;
const LIST: u64 = 0xE0C0_0002;
const STATUS: u64 = 0xE0C0_0003;
const NOTE: u64 = 0xE0C0_0004;

/// A strip at the bottom of `r`: a status line must not cover what it describes.
fn strip(r: Rect) -> Rect {
    Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0)
}

/// Named areas that are not buttons (gauges, idle music) become text; a button nothing
/// listens to is disabled.
fn finish<A>(frame: &mut Frame<A>) {
    for n in &mut frame.a11y_nodes {
        if n.role == Role::Button && !frame.hits.iter().any(|h| h.id == n.id && h.action.is_some()) {
            n.enabled = false;
        }
    }
    let extra: Vec<A11yNode> = frame
        .hits
        .iter()
        .filter(|h| h.opaque && !h.name.is_empty() && h.action.is_none() && h.rect != frame.bounds)
        .filter(|h| !frame.a11y_nodes.iter().any(|n| n.id == h.id))
        .map(|h| node(h.id.0, Role::Text, h.name.clone(), h.rect))
        .collect();
    frame.a11y_nodes.extend(extra);
}

/// Puts the rows with role `ListItem` into a list.
fn list(nodes: &mut Vec<A11yNode>, name: &str) {
    let rows = nodes.iter().filter(|n| n.role == Role::ListItem).map(|n| n.rect);
    let area = rows.reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
    });
    let Some(area) = area else { return };
    for n in nodes.iter_mut().filter(|n| n.role == Role::ListItem) {
        n.parent = Some(WidgetId(LIST));
    }
    nodes.insert(0, node(LIST, Role::List, name.to_string(), area));
}

fn plain<A: Clone>(frame: &Frame<A>) -> Frame<()> {
    let hit = |h: &Hit<A>| Hit {
        rect: h.rect,
        clip: h.clip,
        id: h.id,
        action: h.action.as_ref().map(|_| ()),
        role: h.role,
        name: h.name.clone(),
        value: None,
        focusable: h.focusable,
        enabled: h.enabled,
        cursor: h.cursor,
        draggable: h.draggable,
        scroll: h.scroll,
        opaque: h.opaque,
        group: h.group,
        checked: h.checked,
        selected: h.selected,
        expanded: h.expanded,
        range: h.range,
        tooltip: None,
        focus_as: h.focus_as,
    };
    Frame {
        bounds: frame.bounds,
        hits: frame.hits.iter().map(hit).collect(),
        a11y_nodes: frame.a11y_nodes.clone(),
        ..Frame::default()
    }
}

/// Two pictures may use the same ids: each part gets its own space.
fn space(part: usize, id: WidgetId) -> WidgetId {
    WidgetId(id.0 ^ (part as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

fn moved(r: Rect, by: Point) -> Rect {
    Rect::new(r.x + by.x, r.y + by.y, r.w, r.h)
}

/// One tree for a window `size` large; `focus` is `(part, id in that part)`.
fn merge(parts: Vec<Part>, size: (f32, f32), focus: Option<(usize, WidgetId)>, root: &str) -> A11yTree {
    let mut all = Frame::<()> { bounds: Rect::new(0.0, 0.0, size.0, size.1), ..Frame::default() };
    for (i, part) in parts.into_iter().enumerate() {
        let group = part.group.map(|(role, name)| {
            let id = space(i, WidgetId(GROUP));
            let mut n = node(id.0, role, name, moved(part.frame.bounds, part.at));
            n.parent = None;
            all.a11y_nodes.push(n);
            id
        });
        for mut n in part.frame.a11y_nodes {
            n.id = space(i, n.id);
            n.parent = n.parent.map(|p| space(i, p)).or(group);
            n.rect = moved(n.rect, part.at);
            all.a11y_nodes.push(n);
        }
        for mut h in part.frame.hits {
            h.id = space(i, h.id);
            h.rect = moved(h.rect, part.at);
            h.clip = h.clip.map(|c| moved(c, part.at));
            h.focus_as = h.focus_as.map(|f| space(i, f));
            all.hits.push(h);
        }
    }
    A11yTree::build(&all, focus.map(|(i, id)| space(i, id)), root)
}

fn action<A: Clone>(frame: &Frame<A>, id: WidgetId) -> Option<A> {
    frame.hit(id).and_then(|h| h.action.clone())
}

fn clock(data: &BarData) -> String {
    let (_, month, day, weekday) = data.system.date;
    let date = bar_faces::date_label(month, day, weekday, i18n::language() == i18n::Language::Uk);
    format!("{} {}, {date}", tr("Calendar"), data.clock)
}

/// The bar's own picture: app buttons, widgets and the pill. Returns the pill field's id.
fn bar_frame(frame: &mut Frame<Msg>, data: &BarData) -> Option<WidgetId> {
    let open = data.actions.open;
    // Without its mark the pill is too narrow to be typed into. (The microphone gives way to the volume.)
    let inline = frame.hits.iter().any(|h| h.action == Some(Msg::OpenChat));
    let mut field = None;
    let nodes = std::mem::take(&mut frame.a11y_nodes);
    let mut out = Vec::with_capacity(nodes.len() + 1);
    for mut n in nodes {
        let mut status = None;
        match action(frame, n.id) {
            Some(Msg::Activate(i)) => {
                if let Some(a) = data.apps.get(i) {
                    n.name = a11y_names::app_button(&a.name, a.windows.len(), a.active, a.attention);
                    if matches!(open, Some(PanelKind::App(j) | PanelKind::AppMenu(j)) if j == i) {
                        n.expanded = Some(true);
                    }
                }
            }
            Some(Msg::Open(PanelKind::Echo)) => {
                if inline {
                    n.role = Role::Edit;
                    n.name = tr("Ask Echo").into();
                    n.value = Some(data.ask.text.clone());
                    field = Some(n.id);
                }
                let text = if data.ask.busy {
                    tr("Thinking…").to_string()
                } else {
                    match pill_state(&data.pill, data.now) {
                        echo_core::pill::PillView::Idle { .. } => tr("Ready").into(),
                        _ => view::pill_status(data),
                    }
                };
                status = Some(node(STATUS, Role::Text, text, strip(n.rect)));
            }
            Some(Msg::Weather(super::popups::weather::WeatherMsg::Forecast(forecast))) => {
                n.expanded = Some(open == Some(PanelKind::Weather) && data.weather_card.forecast == forecast);
            }
            Some(Msg::Open(kind)) => {
                n.expanded = Some(open == Some(kind));
                match kind {
                    PanelKind::Calendar => n.name = clock(data),
                    PanelKind::Volume => n.name = a11y_names::volume(data.system.volume, data.system.muted),
                    PanelKind::Keyboard => {
                        let code = super::bar_layout_view::layout_label(&data.system.layout);
                        n.name = format!("{}: {code}", tr("Keyboard layout"));
                    }
                    // Radio widgets open the same panel but keep their own names.
                    PanelKind::Quick if n.name == tr("Quick panel") => {
                        let s = &data.system;
                        n.name = a11y_names::quick_status(s.network, s.volume, s.muted, s.battery);
                    }
                    _ => {}
                }
            }
            Some(Msg::Action(super::actions_view::ActionMsg::ActivatePlayer)) => {
                if let Some(m) = &data.actions.music {
                    n.name = format!("{}, {}. {}", m.title, m.artist, n.name);
                }
            }
            _ => {}
        }
        out.push(n);
        out.extend(status);
    }
    frame.a11y_nodes = out;
    finish(frame);
    field
}

fn title(kind: PanelKind) -> &'static str {
    tr(match kind {
        PanelKind::BarMenu { .. } => "Bar menu",
        PanelKind::Calendar => "Calendar",
        PanelKind::Volume => "Volume",
        PanelKind::Music => "Music",
        PanelKind::Player => "Choose a music player",
        PanelKind::SystemLoad => "System Load",
        PanelKind::Keyboard => "Keyboard layout",
        PanelKind::Echo => "Echo",
        PanelKind::Network => "Network",
        PanelKind::Weather => "Weather",
        PanelKind::Battery => "Battery",
        PanelKind::Timer => "Timer",
        PanelKind::Password => "Password Generator",
        PanelKind::Aliases => "Aliases",
        PanelKind::Recorder => "Recorder",
        PanelKind::Quick => "Quick panel",
        PanelKind::Tray => "Tray",
        PanelKind::Card => "Clipboard history",
        PanelKind::Update => "Echo update",
        PanelKind::Notifications => "Notifications",
        PanelKind::Downloads => "Downloads",
        _ => "Panel",
    })
}

/// The quick panel: tiles become switches, its rows a list.
fn quick_frame(frame: &mut Frame<Msg>, data: &BarData) {
    let q = &data.quick;
    for i in 0..frame.a11y_nodes.len() {
        let run = action(frame, frame.a11y_nodes[i].id);
        let n = &mut frame.a11y_nodes[i];
        if let Some(Msg::Quick(QuickMsg::Run(command))) = run {
            match command {
                // The command carries what the switch turns to.
                Command::SetRadio(_, to)
                | Command::Airplane(to)
                | Command::Hotspot(to)
                | Command::Dark(to)
                | Command::Hdr(to) => {
                    n.role = Role::Switch;
                    n.checked = Some(!to);
                    n.selected = false;
                }
                Command::Device { id, connect } => {
                    if let Some(d) = q.state.devices.iter().find(|d| d.id == id) {
                        n.name = a11y_names::connect(&d.name, connect);
                    }
                }
                Command::Forget(ssid) => n.name = a11y_names::forget(&ssid),
                _ => {}
            }
        }
        // Revealed or not, it is a password field.
        if q.view == View::Password && n.role == Role::Edit {
            (n.password, n.value) = (true, None);
        }
    }
    let name = match q.view {
        View::Wifi => tr("Wi-Fi networks"),
        View::Bluetooth => tr("Bluetooth devices"),
        View::Sound => tr("Sound output"),
        View::Projection => tr("Projection"),
        View::Power => tr("Power mode"),
        View::Main | View::Password => "",
    };
    list(&mut frame.a11y_nodes, name);
    let off = match q.view {
        View::Wifi if q.state.wifi.radio != Some(true) => Some("Wi-Fi is turned off"),
        View::Bluetooth if q.state.bluetooth != Some(true) => Some("Bluetooth is off"),
        _ => None,
    };
    let note = q.error.or(off).map(tr).or(q.busy.then(|| tr("Working…")));
    let note = match q.view {
        View::Password => note.map(|text| format!("{}. {text}", q.ssid)).or_else(|| Some(q.ssid.clone())),
        _ => note.map(str::to_string),
    };
    if let Some(text) = note {
        let rect = strip(frame.bounds);
        frame.a11y_nodes.push(node(NOTE, Role::Text, text, rect));
    }
}

fn panel_frame(frame: &mut Frame<Msg>, data: &BarData, kind: PanelKind) {
    match kind {
        PanelKind::Calendar => {
            if data.calendar.pane == super::popups::calendar::Pane::Connect {
                for n in &mut frame.a11y_nodes {
                    if n.role == Role::Edit {
                        (n.password, n.value) = (true, None);
                    }
                }
            }
            list(&mut frame.a11y_nodes, tr("Calendar"));
        }
        PanelKind::Quick => quick_frame(frame, data),
        PanelKind::Keyboard => {
            for n in frame.a11y_nodes.iter_mut().filter(|n| n.selected) {
                n.name = format!("{}, {}", n.name, tr("active"));
            }
        }
        // Panels that say their state only in drawn text.
        PanelKind::Echo => {
            let text = view::pill_status(data);
            let rect = strip(frame.bounds);
            frame.a11y_nodes.push(node(NOTE, Role::Text, text, rect));
        }
        PanelKind::Notifications => list(&mut frame.a11y_nodes, tr("Notifications")),
        PanelKind::Downloads => list(&mut frame.a11y_nodes, tr("Downloads")),
        _ => {}
    }
    finish(frame);
}

/// The input window of one screen: the bar and its popup. `keyboard`: the window holds it.
pub fn bar_tree(
    data: &BarData,
    bar: Option<(&Session<Msg>, Point)>,
    panel: Option<(&Session<Msg>, Point, PanelKind)>,
    notif: Option<(&Session<Msg>, Point)>,
    keyboard: bool,
    size: (f32, f32),
) -> A11yTree {
    let mut parts = Vec::new();
    let mut focus = None;
    if let Some((session, at)) = bar {
        let mut frame = session.frame().clone();
        let field = bar_frame(&mut frame, data);
        if keyboard {
            let typed = field.filter(|_| data.ask.focused);
            focus = typed.or(session.interaction.focus()).map(|id| (parts.len(), id));
        }
        parts.push(Part { frame: plain(&frame), at, group: Some((Role::Group, tr("Bar").into())) });
    }
    if let Some((session, at, kind)) = panel {
        let mut frame = session.frame().clone();
        panel_frame(&mut frame, data, kind);
        if keyboard && !data.ask.focused {
            focus = session.interaction.focus().map(|id| (parts.len(), id)).or(focus);
        }
        let role = if matches!(kind, PanelKind::BarMenu { .. }) { Role::Menu } else { Role::Group };
        parts.push(Part { frame: plain(&frame), at, group: Some((role, title(kind).into())) });
    }
    if let Some((session, at)) = notif {
        let mut frame = session.frame().clone();
        finish(&mut frame);
        parts.push(Part { frame: plain(&frame), at, group: Some((Role::Group, tr("Notification").into())) });
    }
    merge(parts, size, focus, tr("Echo bar"))
}

/// What the pill's own window shows besides its widgets.
pub struct PillShown<'a> {
    pub voice: Option<&'a voice::View>,
    /// Prompt, text and whether it is still coming.
    pub answer: Option<(&'a str, &'a str, bool)>,
    pub items: &'a [Item],
    pub selected: usize,
    pub arrowed: bool,
}

/// Nodes, place and focus of one pane.
type PaneKey = (Vec<A11yNode>, Point, Option<WidgetId>);

/// Everything [`pill_tree`] reads; the voice level is not part of it.
#[derive(PartialEq)]
pub struct PillKey {
    /// The field and the panel.
    panes: [Option<PaneKey>; 2],
    voice: Option<(voice::Phase, String)>,
    answer: Option<(String, String, bool)>,
    items: Vec<(String, String)>,
    selected: usize,
    arrowed: bool,
    size: (f32, f32),
}

impl PillKey {
    pub fn new(
        field: Option<(&Session<pill_view::Msg>, Point)>,
        panel: Option<(&Session<pill_view::Msg>, Point)>,
        shown: &PillShown<'_>,
        size: (f32, f32),
    ) -> Self {
        let pane = |p: Option<(&Session<pill_view::Msg>, Point)>| {
            p.map(|(s, at)| (s.frame().a11y_nodes.clone(), at, s.interaction.focus()))
        };
        PillKey {
            panes: [pane(field), pane(panel)],
            voice: shown.voice.map(|v| (v.phase, v.text.clone())),
            answer: shown.answer.map(|(p, t, s)| (p.to_string(), t.to_string(), s)),
            items: shown.items.iter().map(|i| (i.title.clone(), i.detail.clone())).collect(),
            selected: shown.selected,
            arrowed: shown.arrowed,
            size,
        }
    }
}

pub fn pill_tree(
    field: Option<(&Session<pill_view::Msg>, Point)>,
    panel: Option<(&Session<pill_view::Msg>, Point)>,
    shown: &PillShown<'_>,
    size: (f32, f32),
) -> A11yTree {
    let mut parts = Vec::new();
    let mut focus = None;
    if let Some((session, at)) = field {
        let mut frame = session.frame().clone();
        if let Some(view) = shown.voice {
            let (_, status) = pill_view::voice_status(view);
            let text = if view.text.is_empty() || view.text == status {
                status.to_string()
            } else {
                format!("{status} {}", view.text)
            };
            let rect = frame.bounds;
            frame.a11y_nodes.push(node(STATUS, Role::Text, text, rect));
        }
        finish(&mut frame);
        focus = session.interaction.focus().map(|id| (parts.len(), id));
        parts.push(Part { frame: plain(&frame), at, group: None });
    }
    if let Some((session, at)) = panel {
        let mut frame = session.frame().clone();
        if let Some((prompt, text, streaming)) = shown.answer {
            let rect = strip(frame.bounds);
            frame.a11y_nodes.push(node(NOTE, Role::Text, prompt.to_string(), rect));
            frame.a11y_nodes.push(node(STATUS, Role::Text, a11y_names::answer(text, streaming), rect));
        }
        let mut selected = None;
        for i in 0..frame.a11y_nodes.len() {
            let Some(pill_view::Msg::Pick(row)) = action(&frame, frame.a11y_nodes[i].id) else { continue };
            let Some(item) = shown.items.get(row) else { continue };
            let n = &mut frame.a11y_nodes[i];
            n.name = if item.detail.is_empty() {
                tr(&item.title).to_string()
            } else {
                format!("{}, {}", tr(&item.title), item.detail)
            };
            if row == shown.selected {
                selected = Some(n.id);
            }
        }
        list(&mut frame.a11y_nodes, tr("Suggestions"));
        finish(&mut frame);
        if shown.arrowed {
            focus = selected.map(|id| (parts.len(), id)).or(focus);
        }
        parts.push(Part { frame: plain(&frame), at, group: None });
    }
    merge(parts, size, focus, tr("Echo"))
}

pub fn spotlight_tree(session: &Session<spotlight::Msg>, state: &spotlight::State) -> A11yTree {
    let mut frame = session.frame().clone();
    let mut selected = None;
    for i in 0..frame.a11y_nodes.len() {
        let Some(spotlight::Msg::Pick(row)) = action(&frame, frame.a11y_nodes[i].id) else { continue };
        let Some(item) = state.rows.get(row) else { continue };
        let n = &mut frame.a11y_nodes[i];
        n.name = if item.detail.is_empty() {
            tr(&item.title).to_string()
        } else {
            format!("{}, {}", tr(&item.title), item.detail)
        };
        if row == state.selected {
            selected = Some(n.id);
        }
    }
    list(&mut frame.a11y_nodes, tr("Results"));
    if let Some(live) = &state.widget {
        let rect = strip(frame.bounds);
        let text = live.widget.summary(widgets::now_ms());
        frame.a11y_nodes.push(node(STATUS, Role::Text, text, rect));
    }
    finish(&mut frame);
    let focus = selected.filter(|_| state.arrowed && !state.menu).or(session.interaction.focus());
    let size = (spotlight::WIDTH, spotlight::HEIGHT);
    let part = Part { frame: plain(&frame), at: Point::default(), group: None };
    merge(vec![part], size, focus.map(|id| (0, id)), tr("Echo"))
}

#[cfg(test)]
#[path = "uia_surfaces_tests.rs"]
mod tests;
