use super::bar_layout_view::layout_label;
use super::lucide::{self, Icon};
use super::quick_worker::Update;
use super::view::{BarData, Msg};
use echo_core::{
    i18n::tr,
    quick::{self, Command, QuickState, Radio, Tile},
    quick_net::{password_problem, Secret},
    quick_pager,
    textbox::TextBox,
    volume_look,
};
use echo_ui::{
    Color, Cursor, Key, KeyPress, Rect, Response, Role, SliderSpec, Spec, TextAlign, TextOpts, TextStyle, Ui,
};

const MAX_DISPLAYS: usize = 3;
const TILES_PER_PAGE: usize = 4;
const DETAIL_ROWS_PER_PAGE: usize = 5;

const PAD: f32 = 14.0;
const GAP: f32 = 12.0;
const TILE_H: f32 = 52.0;
const TILE_GAP: f32 = 8.0;
const CHEVRON_W: f32 = 28.0;
const PAGER_H: f32 = 22.0;
const NAV_W: f32 = 22.0;
/// The tiles of the main page: two rows of them.
const TILES_H: f32 = 2.0 * TILE_H + TILE_GAP;
/// `focus` after a click on the pager: the arrow keys turn pages.
const PAGER_FOCUS: &str = "quick-pager";
const SLIDER_H: f32 = 44.0;
const SLIDER_GAP: f32 = 8.0;
const FOOTER_H: f32 = 39.0;
const RADIUS_CARD: f32 = 14.0;
const RADIUS_SM: f32 = 10.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Main,
    Wifi,
    Sound,
    Projection,
    Power,
    Bluetooth,
    Password,
}

#[derive(Clone, Debug, PartialEq)]
pub enum QuickMsg {
    /// The mouse wheel over the panel: delta, height of the pointer in it, time.
    Wheel {
        delta: i32,
        y: f32,
        at: u64,
    },
    Open(View),
    Page(usize),
    Drag(String, u8),
    DragEnd,
    Password(String),
    ShowPassword,
    Join,
    Run(Command),
    Settings(&'static str),
    SystemQuickSettings,
}

#[derive(Default)]
pub struct QuickData {
    pub state: QuickState,
    pub view: View,
    pub page: usize,
    /// Pages of the list on screen; the view reports it, the wheel needs it.
    pages: std::cell::Cell<usize>,
    wheel: quick::PageWheel,
    /// Offline renders only: where the track is, in pages. On screen the compositor moves it.
    pub preview: Option<f32>,
    pub loaded: bool,
    pub busy: bool,
    pub error: Option<&'static str>,
    pub ssid: String,
    pub password: TextBox,
    pub show_password: bool,
    pub focus: Option<String>,
    pub dragging: bool,
    brightness_seq: u64,
    busy_seq: u64,
}

impl QuickData {
    pub fn reset(&mut self) {
        (self.view, self.page, self.error, self.busy) = (View::Main, 0, None, false);
        self.leave();
    }
    pub fn open(&mut self, view: View) {
        (self.view, self.page, self.error) = (view, 0, None);
        self.leave();
    }
    /// A wheel event at `y` DIPs from the panel's top. On the main page only the tiles and
    /// their pager take it.
    pub fn wheel(&mut self, delta: i32, y: f32, now: u64) {
        if self.view == View::Main && y >= PAD + TILES_H + 6.0 + PAGER_H {
            return;
        }
        self.page = self.wheel.turn(delta, now, self.page, self.pages.get());
    }

    /// A click on the pager, or an arrow key after one.
    pub fn go_to(&mut self, page: usize) {
        self.page = page;
        self.focus = Some(PAGER_FOCUS.to_owned());
    }

    pub fn leave(&mut self) {
        (self.password, self.show_password) = (TextBox::new(), false);
        (self.focus, self.dragging) = (None, false);
    }
    pub fn ask_password(&mut self, ssid: String) {
        self.open(View::Password);
        self.ssid = ssid;
    }
    pub fn join(&mut self) -> Option<Command> {
        if self.busy {
            return None;
        }
        self.error = password_problem(self.password.text());
        self.error
            .is_none()
            .then(|| Command::ConnectNew { ssid: self.ssid.clone(), password: Secret(self.password.text().into()) })
    }
    pub fn started(&mut self, command: &Command, seq: u64) {
        self.error = None;
        if let Command::Brightness { display, level } = command {
            self.brightness_seq = seq;
            if let Some(d) = self.state.displays.iter_mut().find(|d| &d.id == display) {
                d.level = *level;
            }
        } else {
            (self.busy, self.busy_seq) = (true, seq);
        }
    }
    pub fn receive(&mut self, update: Update) {
        let mut state = update.state;
        if self.dragging || update.seq < self.brightness_seq {
            for new in &mut state.displays {
                if let Some(shown) = self.state.displays.iter().find(|d| d.id == new.id) {
                    new.level = shown.level;
                }
            }
        }
        self.state = state;
        self.error = update.error.or(self.error);
        self.loaded = true;
        if self.busy && update.seq >= self.busy_seq {
            self.busy = false;
            if self.view == View::Password && self.error.is_none() {
                self.open(View::Wifi);
            }
        }
    }

    pub fn key(&mut self, press: KeyPress, volume: Option<f32>) -> Option<Msg> {
        let quick = |m| Some(Msg::Quick(m));
        if self.view == View::Password {
            let shift = press.mods.shift;
            match press.key {
                Key::Enter => return quick(QuickMsg::Join),
                Key::Escape => return quick(QuickMsg::Open(View::Wifi)),
                Key::Left => drop(self.password.left(shift)),
                Key::Right => drop(self.password.right(shift)),
                Key::Home => drop(self.password.home(shift)),
                Key::End => drop(self.password.end(shift)),
                Key::Backspace => drop(self.password.backspace()),
                Key::Delete => drop(self.password.delete()),
                Key::Char('A') if press.mods.ctrl && !press.mods.alt => drop(self.password.select_all()),
                _ => {}
            }
            return None;
        }
        let name = self.focus.clone()?;
        if name == PAGER_FOCUS {
            let last = self.pages.get().saturating_sub(1);
            return match press.key {
                Key::Left if self.page > 0 => quick(QuickMsg::Page(self.page.min(last + 1) - 1)),
                Key::Right if self.page < last => quick(QuickMsg::Page(self.page + 1)),
                _ => None,
            };
        }
        let value = if name == tr("Volume") {
            volume?
        } else {
            let index = name.strip_prefix(tr("Brightness"))?.trim().parse::<usize>().ok()?.checked_sub(1)?;
            f32::from(self.state.displays.get(index)?.level)
        };
        let value = SliderSpec::PERCENT.key(SliderSpec::PERCENT.quantize(value), press.key)?;
        slider_msg(&self.state, &name, value as u8)
    }

    pub fn typed(&mut self, text: &str) {
        if self.view == View::Password {
            self.password.insert(text);
            self.error = None;
        }
    }
    pub fn pasted(&mut self, text: &str) {
        if self.view == View::Password {
            self.password.paste(text.trim_end_matches(['\r', '\n']));
            self.error = None;
        }
    }
}

fn brightness_name(index: usize) -> String {
    format!("{} {}", tr("Brightness"), index + 1)
}

pub fn slider_msg(state: &QuickState, name: &str, value: u8) -> Option<Msg> {
    if name == tr("Volume") {
        return Some(Msg::SetVolume(value));
    }
    let index = name.strip_prefix(tr("Brightness"))?.trim().parse::<usize>().ok()?.checked_sub(1)?;
    let display = state.displays.get(index)?.id.clone();
    Some(run(Command::Brightness { display, level: value }))
}

fn draw_text(ui: &mut Ui<Msg>, s: &str, r: Rect, style: TextStyle, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &style, color, TextOpts { align, ellipsis: true });
}

fn on_off(on: bool) -> &'static str {
    tr(if on { "On" } else { "Off" })
}

fn run(command: Command) -> Msg {
    Msg::Quick(QuickMsg::Run(command))
}

struct TileSpec {
    icon: Icon,
    title: &'static str,
    sub: String,
    on: bool,
    msg: Msg,
    split_page: Option<(Msg, &'static str)>,
    subpage_chevron: bool,
}

fn tile_spec(data: &QuickData, tile: Tile) -> TileSpec {
    let s = &data.state;
    let open = |view| Msg::Quick(QuickMsg::Open(view));
    let link = |icon, title, uri| TileSpec {
        icon,
        title,
        sub: tr("Settings").to_owned(),
        on: false,
        msg: Msg::Quick(QuickMsg::Settings(uri)),
        split_page: None,
        subpage_chevron: false,
    };
    match tile {
        Tile::Wifi => {
            let on = s.wifi.radio == Some(true);
            let current = s.wifi.networks.iter().find(|n| n.connected);
            let sub = if on {
                current.map_or_else(|| on_off(true).to_owned(), |n| n.ssid.clone())
            } else {
                on_off(false).to_owned()
            };
            TileSpec {
                icon: if on { Icon::Wifi } else { Icon::WifiOff },
                title: "Wi-Fi",
                sub,
                on,
                msg: run(Command::SetRadio(Radio::Wifi, !on)),
                split_page: Some((open(View::Wifi), tr("Wi-Fi networks"))),
                subpage_chevron: false,
            }
        }
        Tile::Bluetooth => {
            let on = s.bluetooth == Some(true);
            let connected = s.devices.iter().find(|d| d.connected);
            let sub = if on {
                connected.map_or_else(|| on_off(true).to_owned(), |d| d.name.clone())
            } else {
                on_off(false).to_owned()
            };
            TileSpec {
                icon: if on { Icon::Bluetooth } else { Icon::BluetoothOff },
                title: "Bluetooth",
                sub,
                on,
                msg: run(Command::SetRadio(Radio::Bluetooth, !on)),
                split_page: Some((open(View::Bluetooth), tr("Bluetooth devices"))),
                subpage_chevron: false,
            }
        }
        Tile::Airplane => {
            let on = s.airplane() == Some(true);
            TileSpec {
                icon: Icon::Plane,
                title: tr("Airplane"),
                sub: on_off(on).into(),
                on,
                msg: run(Command::Airplane(!on)),
                split_page: None,
                subpage_chevron: false,
            }
        }
        Tile::Hotspot => {
            let on = s.hotspot == Some(true);
            TileSpec {
                icon: Icon::RadioTower,
                title: tr("Hotspot"),
                sub: on_off(on).into(),
                on,
                msg: run(Command::Hotspot(!on)),
                split_page: None,
                subpage_chevron: false,
            }
        }
        Tile::Theme => {
            let dark = s.dark == Some(true);
            TileSpec {
                icon: if dark { Icon::Moon } else { Icon::Sun },
                title: tr("Dark mode"),
                sub: on_off(dark).into(),
                on: dark,
                msg: run(Command::Dark(!dark)),
                split_page: None,
                subpage_chevron: false,
            }
        }
        Tile::Sound => {
            let current = s.outputs.iter().find(|o| o.current).map_or_else(String::new, |o| o.name.clone());
            TileSpec {
                icon: Icon::Volume,
                title: tr("Sound output"),
                sub: current,
                on: false,
                msg: open(View::Sound),
                split_page: None,
                subpage_chevron: true,
            }
        }
        Tile::Projection => {
            let sub = s.projection.map_or(tr("Displays"), |p| tr(p.label()));
            TileSpec {
                icon: Icon::Monitor,
                title: tr("Projection"),
                sub: sub.into(),
                on: false,
                msg: open(View::Projection),
                split_page: None,
                subpage_chevron: true,
            }
        }
        Tile::Power => {
            let sub = s.power.map_or("", |p| tr(p.label()));
            TileSpec {
                icon: Icon::Zap,
                title: tr("Power mode"),
                sub: sub.into(),
                on: false,
                msg: open(View::Power),
                split_page: None,
                subpage_chevron: true,
            }
        }
        Tile::Hdr => {
            let on = s.hdr == Some(true);
            TileSpec {
                icon: Icon::Sparkles,
                title: "HDR",
                sub: on_off(on).into(),
                on,
                msg: run(Command::Hdr(!on)),
                split_page: None,
                subpage_chevron: false,
            }
        }
        Tile::Cast => link(Icon::Cast, tr("Cast"), quick::CAST_URI),
        Tile::NightLight => link(Icon::Moon, tr("Night light"), quick::NIGHT_LIGHT_URI),
        Tile::EnergySaver => link(Icon::Leaf, tr("Energy saver"), quick::ENERGY_SAVER_URI),
        Tile::Accessibility => link(Icon::Accessibility, tr("Accessibility"), quick::ACCESSIBILITY_URI),
    }
}

fn tile_body(ui: &mut Ui<Msg>, r: Rect, spec: &TileSpec, right_limit: f32) {
    let t = ui.theme();
    let title_style = TextStyle::new(12.0, 600);
    let sub_style = TextStyle::new(11.0, 400);
    let icon_r = Rect::new(r.x + 10.0, r.y + (r.h - 18.0) / 2.0, 18.0, 18.0);
    lucide::draw(ui, spec.icon, icon_r, 18.0, if spec.on { t.accent } else { t.icon });
    let tx = icon_r.right() + 10.0;
    let tw = (right_limit - tx).max(0.0);
    if spec.sub.is_empty() {
        draw_text(ui, spec.title, Rect::new(tx, r.y, tw, r.h), title_style, t.text, TextAlign::Start);
    } else {
        draw_text(ui, spec.title, Rect::new(tx, r.y + 10.0, tw, 16.0), title_style, t.text, TextAlign::Start);
        draw_text(ui, &spec.sub, Rect::new(tx, r.y + 27.0, tw, 15.0), sub_style, t.text_dim, TextAlign::Start);
    }
}

/// A widget of a tile, or nothing for a tile of a page that is only seen sliding.
fn tile_widget(ui: &mut Ui<Msg>, live: bool, key: impl std::hash::Hash, r: Rect, spec: Spec<Msg>) -> Response {
    if !live {
        return Response::default();
    }
    let id = ui.make_id(&key);
    ui.widget(id, r, spec)
}

fn draw_tile(ui: &mut Ui<Msg>, key: &str, r: Rect, spec: TileSpec, live: bool) {
    let t = ui.theme();
    let name = if spec.sub.is_empty() { spec.title.to_owned() } else { format!("{}: {}", spec.title, spec.sub) };
    let base_fill = if spec.on { t.accent_bg } else { t.fill };

    if let Some((open_msg, chevron_name)) = spec.split_page.clone() {
        let main_r = Rect::new(r.x, r.y, r.w - CHEVRON_W, r.h);
        let chev_r = Rect::new(r.right() - CHEVRON_W, r.y, CHEVRON_W, r.h);

        let mut main_w = Spec::clickable(Role::Button, name, spec.msg.clone());
        main_w.selected = spec.on;
        main_w.checked = Some(spec.on);
        let main_resp = tile_widget(ui, live, (key, "toggle"), main_r, main_w);
        let chev_w = Spec::clickable(Role::Button, chevron_name, open_msg);
        let chev_resp = tile_widget(ui, live, (key, "open"), chev_r, chev_w);

        ui.fill(r, RADIUS_CARD, base_fill);
        ui.clip(r, RADIUS_CARD, |ui| {
            if main_resp.pressed {
                ui.fill(main_r, 0.0, t.hover);
            } else if main_resp.hovered {
                ui.fill(main_r, 0.0, t.fill_hover);
            }
            if chev_resp.pressed {
                ui.fill(chev_r, 0.0, t.hover);
            } else if chev_resp.hovered {
                ui.fill(chev_r, 0.0, t.fill_hover);
            }
            ui.fill(Rect::new(chev_r.x, r.y, 1.0, r.h), 0.0, t.line);
        });
        let border = if spec.on {
            t.accent_line_strong
        } else if main_resp.hovered || chev_resp.hovered {
            t.accent_line
        } else {
            t.line
        };
        ui.stroke(r, RADIUS_CARD, 1.0, border);
        tile_body(ui, r, &spec, main_r.right() - 6.0);
        lucide::draw(ui, Icon::ChevronRight, chev_r, 15.0, if chev_resp.hovered { t.text } else { t.text_dim });
        return;
    }

    let mut w = Spec::clickable(Role::Button, name, spec.msg.clone());
    w.selected = spec.on;
    let resp = tile_widget(ui, live, key, r, w);
    let fill = if spec.on {
        t.accent_bg
    } else if resp.pressed {
        t.hover
    } else if resp.hovered {
        t.fill_hover
    } else {
        t.fill
    };
    let border = if spec.on {
        t.accent_line_strong
    } else if resp.hovered {
        t.accent_line
    } else {
        t.line
    };
    ui.fill(r, RADIUS_CARD, fill);
    ui.stroke(r, RADIUS_CARD, 1.0, border);
    let right_pad = if spec.subpage_chevron { 26.0 } else { 10.0 };
    tile_body(ui, r, &spec, r.right() - right_pad);
    if spec.subpage_chevron {
        lucide::draw(ui, Icon::ChevronRight, Rect::new(r.right() - 24.0, r.y, 16.0, r.h), 15.0, t.text_dim);
    }
}

/// The strip of dots of a pager whose row starts at `y`; its hit boxes reach 3 DIPs further.
fn dot_strip(r: Rect, y: f32, pages: usize) -> Rect {
    let dots_w = quick_pager::dots_width(pages);
    let total_w = NAV_W + 8.0 + dots_w + 8.0 + NAV_W;
    Rect::new(r.x + (r.w - total_w) / 2.0 + NAV_W + 8.0, y, dots_w, PAGER_H)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let at = |a: f32, b: f32| a + (b - a) * t;
    Color { r: at(a.r, b.r), g: at(a.g, b.g), b: at(a.b, b.b), a: at(a.a, b.a) }
}

fn pager_dots(ui: &mut Ui<Msg>, data: &QuickData, r: Rect, y: f32, items: usize, per_page: usize) {
    let pages = quick::page_count(items, per_page);
    data.pages.set(pages);
    if pages < 2 {
        return;
    }
    let t = ui.theme();
    let page = data.page.min(pages - 1);
    let at = data.preview.unwrap_or(page as f32);
    let strip = dot_strip(r, y, pages);

    let nav_btn = |ui: &mut Ui<Msg>, key: &str, x: f32, icon: Icon, label: &str, target: Option<usize>| {
        let btn = Rect::new(x, y, NAV_W, PAGER_H);
        if let Some(p) = target {
            let id = ui.make_id(key);
            let resp = ui.widget(id, btn, Spec::clickable(Role::Button, label, Msg::Quick(QuickMsg::Page(p))));
            if resp.hovered || resp.pressed {
                ui.fill(btn, RADIUS_SM, if resp.pressed { t.hover } else { t.fill_hover });
                ui.stroke(btn, RADIUS_SM, 1.0, t.line);
            }
            lucide::draw(ui, icon, btn, 14.0, if resp.hovered { t.text } else { t.text_dim });
        } else {
            let id = ui.make_id(key);
            ui.a11y_text(id, Role::Button, label, btn);
            lucide::draw(ui, icon, btn, 14.0, t.text_dim.mul_alpha(0.35));
        }
    };

    nav_btn(ui, "prev", strip.x - 8.0 - NAV_W, Icon::ChevronLeft, tr("Previous page"), (page > 0).then(|| page - 1));

    // Clipped as one group, so that the sliding layer can take the dots out of the picture.
    ui.clip(dots_clip(strip), 0.0, |ui| {
        for i in 0..pages {
            let target = quick_pager::dot(i, pages, page as f32);
            let hit_r = Rect::new(strip.x + target.x - 3.0, y, target.w + 6.0, PAGER_H);
            let id = ui.make_id(&("dot", i));
            let label = format!("{} {}", tr("Page"), i + 1);
            let mut spec = Spec::clickable(Role::Button, label, Msg::Quick(QuickMsg::Page(i)));
            spec.selected = i == page;
            let resp = ui.widget(id, hit_r, spec);
            let dot = quick_pager::dot(i, pages, at);
            let dot_r = Rect::new(strip.x + dot.x, y + (PAGER_H - quick_pager::DOT) / 2.0, dot.w, quick_pager::DOT);
            let rest = if resp.hovered { t.text_dim } else { t.track };
            ui.fill(dot_r, quick_pager::DOT / 2.0, mix(rest, t.accent, dot.weight));
        }
    });

    let next_x = strip.right() + 8.0;
    nav_btn(ui, "next", next_x, Icon::ChevronRight, tr("Next page"), (page + 1 < pages).then(|| page + 1));
}

fn dots_clip(strip: Rect) -> Rect {
    Rect::new(strip.x - 3.0, strip.y, strip.w + 6.0, strip.h)
}

/// What the sliding layer of the main page needs to know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagerSpec {
    /// The clip of the tiles, and of the dots: both are cut out of the panel's picture.
    pub viewport: Rect,
    pub dots_clip: Rect,
    pub dots: Rect,
    pub stride: f32,
    pub page: usize,
    pub pages: usize,
}

fn pager_layout(r: Rect, page: usize, pages: usize) -> PagerSpec {
    let w = r.w - 2.0 * PAD;
    // A DIP wider than the tiles, so that their borders are whole.
    let viewport = Rect::new(r.x + PAD, r.y + PAD, w, TILES_H).inflate(1.0);
    let dots = dot_strip(r, r.y + PAD + TILES_H + 6.0, pages);
    PagerSpec { viewport, dots_clip: dots_clip(dots), dots, stride: w + TILE_GAP, page: page.min(pages - 1), pages }
}

/// The pages of the panel painted in `r`, when there is something to slide.
pub fn pager_spec(data: &QuickData, r: Rect) -> Option<PagerSpec> {
    let pages = quick::page_count(quick::tiles(&data.state).len(), TILES_PER_PAGE);
    (data.view == View::Main && pages > 1).then(|| pager_layout(r, data.page, pages))
}

/// The page a hit of the pager's dots leads to.
pub fn dot_page(msg: &Msg) -> Option<usize> {
    match msg {
        Msg::Quick(QuickMsg::Page(page)) => Some(*page),
        _ => None,
    }
}

/// `mark`: which of several displays this is, its number and its name.
fn quick_slider(
    ui: &mut Ui<Msg>,
    card: Rect,
    (icon, icon_dim): (Icon, bool),
    name: &str,
    mark: Option<(usize, &str)>,
    value: f32,
    focused: bool,
) {
    let t = ui.theme();
    ui.fill(card, RADIUS_CARD, t.fill);
    ui.stroke(card, RADIUS_CARD, 1.0, if focused { t.accent_line } else { t.line });
    let icon_r = Rect::new(card.x + 8.0, card.y + (card.h - 32.0) / 2.0, 32.0, 32.0);
    lucide::draw(ui, icon, icon_r, 18.0, if icon_dim { t.text_dim } else { t.icon });
    if let Some((number, _)) = mark {
        let r = Rect::new(icon_r.right() - 6.0, icon_r.y + 14.0, 10.0, 14.0);
        draw_text(ui, &number.to_string(), r, TextStyle::new(10.0, 600), t.text, TextAlign::Start);
    }

    let pct_r = Rect::new(card.right() - 8.0 - 36.0, card.y, 36.0, card.h);
    let v = SliderSpec::PERCENT.quantize(value);
    draw_text(ui, &format!("{v:.0}%"), pct_r, TextStyle::new(12.0, 400), t.text_dim, TextAlign::End);

    let area = Rect::new(
        icon_r.right() + 10.0,
        card.y + (card.h - 24.0) / 2.0,
        (pct_r.x - 10.0 - (icon_r.right() + 10.0)).max(20.0),
        24.0,
    );
    // The name takes the free space above the track, so the panel stays as tall as it was.
    let area = match mark {
        Some((_, display)) if !display.is_empty() => {
            draw_text(
                ui,
                display,
                Rect::new(area.x, card.y + 5.0, area.w, 14.0),
                TextStyle::new(10.0, 400),
                t.text_dim,
                TextAlign::Start,
            );
            Rect::new(area.x, card.bottom() - 25.0, area.w, 22.0)
        }
        _ => area,
    };
    let id = ui.make_id(name);
    let mut spec: Spec<Msg> = Spec::focusable(Role::Slider, name);
    spec.draggable = true;
    spec.value = Some(format!("{v}"));
    spec.range = Some((0.0, 100.0, v));
    spec.cursor = Cursor::Hand;
    let resp = ui.widget(id, area, spec);

    let knob = 14.0;
    let (x0, width) = (area.x + knob / 2.0, (area.w - knob).max(0.0));
    let cy = area.center().y;
    let kx = x0 + width * SliderSpec::PERCENT.frac(v);
    let track_h = 6.0;
    let track = Rect::new(area.x, cy - track_h / 2.0, area.w, track_h);
    ui.fill(track, track_h / 2.0, t.track);
    ui.stroke(track, track_h / 2.0, 1.0, t.line);
    let fill_w = (kx - track.x).max(0.0);
    if fill_w > 0.0 {
        ui.fill(Rect::new(track.x, track.y, fill_w, track_h), track_h / 2.0, t.accent);
    }
    let grow = if resp.hovered || resp.pressed { 1.0 } else { 0.0 };
    let thumb = Rect::new(kx - knob / 2.0, cy - knob / 2.0, knob, knob).inflate(grow);
    ui.fill(thumb, thumb.w / 2.0, if resp.pressed { t.accent_pressed } else { t.accent });
    if resp.focus_visible {
        ui.stroke(area.inflate(2.0), t.radius_sm, 1.5, t.focus_ring);
    }
}

fn chip_button(ui: &mut Ui<Msg>, key: &str, r: Rect, icon: Option<Icon>, label: &str, msg: Msg) {
    draw_button(ui, key, r, icon, label, false, msg);
}

/// A chip with its name only for screen readers.
fn icon_button(ui: &mut Ui<Msg>, key: &str, r: Rect, icon: Icon, name: &str, msg: Msg) {
    let t = ui.theme();
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, name, msg));
    ui.fill(r, RADIUS_SM, if resp.hovered { t.fill_hover } else { t.fill });
    ui.stroke(r, RADIUS_SM, 1.0, if resp.hovered { t.accent_line } else { t.line });
    lucide::draw(ui, icon, r, 15.0, t.text);
}

fn primary_button(ui: &mut Ui<Msg>, key: &str, r: Rect, label: &str, msg: Msg) {
    draw_button(ui, key, r, None, label, true, msg);
}

fn draw_button(ui: &mut Ui<Msg>, key: &str, r: Rect, icon: Option<Icon>, label: &str, primary: bool, msg: Msg) {
    let t = ui.theme();
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, msg));
    let fill = if primary {
        if resp.pressed {
            t.accent_pressed
        } else if resp.hovered {
            t.accent_hover
        } else {
            t.accent_bg
        }
    } else if resp.pressed {
        t.hover
    } else if resp.hovered {
        t.fill_hover
    } else {
        t.fill
    };
    let border = if primary {
        t.accent_line_strong
    } else if resp.hovered {
        t.accent_line
    } else {
        t.line
    };
    ui.fill(r, RADIUS_SM, fill);
    ui.stroke(r, RADIUS_SM, 1.0, border);
    let style = TextStyle::new(11.0, if primary { 600 } else { 400 });
    let text_color = if primary && resp.hovered { t.on_accent } else { t.text };
    if let Some(ic) = icon {
        let tw = ui.measure(label, &style).x;
        let content_w = (15.0 + 6.0 + tw).min(r.w - 12.0);
        let sx = r.x + ((r.w - content_w) / 2.0).max(6.0);
        lucide::draw(ui, ic, Rect::new(sx, r.y + (r.h - 15.0) / 2.0, 15.0, 15.0), 15.0, text_color);
        let tx = sx + 21.0;
        draw_text(
            ui,
            label,
            Rect::new(tx, r.y, (r.right() - 6.0 - tx).max(0.0), r.h),
            style,
            text_color,
            TextAlign::Start,
        );
    } else {
        draw_text(
            ui,
            label,
            Rect::new(r.x + 8.0, r.y, (r.w - 16.0).max(0.0), r.h),
            style,
            text_color,
            TextAlign::Center,
        );
    }
}

fn error_banner(ui: &mut Ui<Msg>, r: Rect, message: &str) {
    let t = ui.theme();
    ui.fill(r, RADIUS_SM, t.danger_bg);
    draw_text(
        ui,
        message,
        Rect::new(r.x + 10.0, r.y, r.w - 20.0, r.h),
        TextStyle::new(11.0, 400),
        t.danger,
        TextAlign::Start,
    );
}

fn volume_icon(level: f32, muted: bool) -> (Icon, bool) {
    let icon = if volume_look::silent(level, muted) {
        Icon::VolumeOff
    } else {
        Icon::Speaker(volume_look::waves(volume_look::percent(level)))
    };
    (icon, muted)
}

fn main_view(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let q = &data.quick;
    let x = r.x + PAD;
    let w = r.w - 2.0 * PAD;
    let mut y = r.y + PAD;

    let tiles = quick::tiles(&q.state);
    let tile_w = (w - TILE_GAP) / 2.0;
    let grid = |ui: &mut Ui<Msg>, page: usize, shift: f32, live: bool| {
        for (i, &kind) in quick::page_of(&tiles, page, TILES_PER_PAGE).iter().enumerate() {
            let rect = Rect::new(
                x + shift + (i % 2) as f32 * (tile_w + TILE_GAP),
                y + (i / 2) as f32 * (TILE_H + TILE_GAP),
                tile_w,
                TILE_H,
            );
            draw_tile(ui, &format!("{kind:?}"), rect, tile_spec(q, kind), live);
        }
    };
    let pages = quick::page_count(tiles.len(), TILES_PER_PAGE);
    if pages > 1 {
        // All pages on one track; only the one it is heading for can be clicked.
        let spec = pager_layout(r, q.page, pages);
        let at = q.preview.unwrap_or(spec.page as f32);
        ui.clip(spec.viewport, 0.0, |ui| {
            for page in 0..pages {
                let shift = quick_pager::track_offset(at - page as f32, spec.stride);
                grid(ui, page, shift, page == spec.page);
            }
        });
    } else {
        grid(ui, 0, 0.0, true);
    }
    y += TILES_H;

    if quick::page_count(tiles.len(), TILES_PER_PAGE) > 1 {
        y += 6.0;
        pager_dots(ui, q, r, y, tiles.len(), TILES_PER_PAGE);
        y += PAGER_H;
    }

    let has_slider = data.system.volume.is_some() || !q.state.displays.is_empty();
    if has_slider {
        y += GAP;
        if let Some(volume) = data.system.volume {
            let name = tr("Volume");
            quick_slider(
                ui,
                Rect::new(x, y, w, SLIDER_H),
                volume_icon(volume, data.system.muted),
                name,
                None,
                volume * 100.0,
                q.focus.as_deref() == Some(name),
            );
            y += SLIDER_H + SLIDER_GAP;
        }
        for (i, display) in q.state.displays.iter().take(MAX_DISPLAYS).enumerate() {
            let name = brightness_name(i);
            let shown = if display.id == "lcd" { tr("Built-in display") } else { &display.name };
            let mark = (q.state.displays.len() > 1).then_some((i + 1, shown));
            quick_slider(
                ui,
                Rect::new(x, y, w, SLIDER_H),
                (Icon::Sun, false),
                &name,
                mark,
                f32::from(display.level),
                q.focus.as_deref() == Some(&name),
            );
            y += SLIDER_H + SLIDER_GAP;
        }
        y -= SLIDER_GAP;
    }

    if let Some(err) = q.error {
        y += 8.0;
        error_banner(ui, Rect::new(x, y, w, 24.0), tr(err));
    }

    let footer_y = r.bottom() - PAD - FOOTER_H;
    let t = ui.theme();
    ui.fill(Rect::new(x, footer_y, w, 1.0), 0.0, t.line);
    let row_y = footer_y + 9.0;
    let row_h = 30.0;

    let sys_label = tr("System Quick Settings");
    let sys_style = TextStyle::new(11.0, 400);
    let sys_w = (15.0 + 6.0 + ui.measure(sys_label, &sys_style).x + 20.0).min((w - 76.0).max(0.0));
    let sys_r = Rect::new(x + w - sys_w, row_y, sys_w, row_h);
    chip_button(
        ui,
        "system-quick-settings",
        sys_r,
        Some(Icon::Sliders),
        sys_label,
        Msg::Quick(QuickMsg::SystemQuickSettings),
    );

    let left_w = (sys_r.x - x - 8.0).max(0.0);
    if q.busy || !q.loaded {
        draw_text(
            ui,
            tr("Working…"),
            Rect::new(x, row_y, left_w, row_h),
            TextStyle::new(12.0, 400),
            t.text_dim,
            TextAlign::Start,
        );
    } else if let Some(battery) = data.system.battery {
        let bat_r = Rect::new(x, row_y, left_w.min(72.0), row_h);
        let id = ui.make_id("battery-info");
        let label = format!("{} {battery}%", tr("Battery"));
        let resp = ui.widget(
            id,
            bat_r,
            Spec::clickable(Role::Button, label, Msg::Quick(QuickMsg::Settings(quick::ENERGY_SAVER_URI))),
        );
        if resp.hovered || resp.pressed {
            ui.fill(bat_r, RADIUS_SM, t.hover);
        }
        let icon = if data.system.charging { Icon::BatteryCharging } else { Icon::Battery(battery) };
        let icon_color = if !data.system.charging && battery <= 15 {
            t.danger
        } else if resp.hovered {
            t.text
        } else {
            t.text_dim
        };
        lucide::draw(ui, icon, Rect::new(bat_r.x + 4.0, row_y + (row_h - 16.0) / 2.0, 16.0, 16.0), 16.0, icon_color);
        let text_color = if resp.hovered { t.text } else { t.text_dim };
        draw_text(
            ui,
            &format!("{battery}%"),
            Rect::new(bat_r.x + 26.0, row_y, (bat_r.w - 28.0).max(0.0), row_h),
            TextStyle::new(12.0, 400),
            text_color,
            TextAlign::Start,
        );
    }
}

fn subpage_header(ui: &mut Ui<Msg>, r: Rect, title: &str, parent: View) -> f32 {
    let t = ui.theme();
    let x = r.x + PAD;
    let w = r.w - 2.0 * PAD;
    let y = r.y + PAD;
    let back_label = tr("Back");
    let back_style = TextStyle::new(12.0, 400);
    let back_w = (16.0 + 4.0 + ui.measure(back_label, &back_style).x + 16.0).max(66.0);
    let back_r = Rect::new(x, y, back_w, 28.0);
    let id = ui.make_id("back");
    let resp = ui.widget(id, back_r, Spec::clickable(Role::Button, back_label, Msg::Quick(QuickMsg::Open(parent))));
    ui.fill(
        back_r,
        RADIUS_SM,
        if resp.pressed {
            t.hover
        } else if resp.hovered {
            t.fill_hover
        } else {
            t.fill
        },
    );
    ui.stroke(back_r, RADIUS_SM, 1.0, if resp.hovered { t.accent_line } else { t.line });
    let ic_c = t.text;
    lucide::draw(ui, Icon::ArrowLeft, Rect::new(back_r.x + 8.0, back_r.y + 6.0, 16.0, 16.0), 16.0, ic_c);
    draw_text(
        ui,
        back_label,
        Rect::new(back_r.x + 26.0, back_r.y, back_r.w - 32.0, back_r.h),
        back_style,
        t.text,
        TextAlign::Start,
    );

    let tx = back_r.right() + 10.0;
    draw_text(
        ui,
        title,
        Rect::new(tx, y, (x + w - tx).max(0.0), 28.0),
        TextStyle::new(13.0, 600),
        t.text,
        TextAlign::Start,
    );
    ui.fill(Rect::new(x, y + 35.0, w, 1.0), 0.0, t.line);
    y + 46.0
}

fn switch_card(ui: &mut Ui<Msg>, r: Rect, title: &str, radio: Radio, on: bool) {
    let t = ui.theme();
    let status = on_off(on);
    let id = ui.make_id("radio");
    let mut spec = Spec::clickable(Role::Switch, format!("{title}: {status}"), run(Command::SetRadio(radio, !on)));
    spec.checked = Some(on);
    let resp = ui.widget(id, r, spec);
    ui.fill(r, RADIUS_CARD, if resp.hovered { t.fill_hover } else { t.fill });
    ui.stroke(r, RADIUS_CARD, 1.0, if resp.hovered { t.accent_line } else { t.line });
    let tw = (r.w - 64.0).max(0.0);
    draw_text(
        ui,
        title,
        Rect::new(r.x + 12.0, r.y + 7.0, tw, 16.0),
        TextStyle::new(12.0, 600),
        t.text,
        TextAlign::Start,
    );
    draw_text(
        ui,
        status,
        Rect::new(r.x + 12.0, r.y + 24.0, tw, 15.0),
        TextStyle::new(11.0, 400),
        t.text_dim,
        TextAlign::Start,
    );
    let track = Rect::new(r.right() - 48.0, r.y + (r.h - 20.0) / 2.0, 36.0, 20.0);
    ui.fill(track, 10.0, if on { t.accent } else { t.track });
    ui.stroke(track, 10.0, 1.0, if on { t.accent_line_strong } else { t.line });
    let kx = if on { track.right() - 17.0 } else { track.x + 3.0 };
    ui.fill(Rect::new(kx, track.y + 3.0, 14.0, 14.0), 7.0, t.knob);
}

struct DetailRow {
    key: String,
    icon: Icon,
    icon_dim: bool,
    lock: bool,
    title: String,
    sub: String,
    selected: bool,
    check: bool,
    msg: Option<Msg>,
    side: Option<(&'static str, Msg)>,
}

fn wifi_rows(s: &QuickState) -> Vec<DetailRow> {
    s.wifi
        .networks
        .iter()
        .map(|n| {
            let (status, msg) = if n.connected {
                (tr("Connected — click to disconnect"), run(Command::Disconnect))
            } else if quick::connects_directly(n) {
                (tr(if n.saved { "Saved" } else { "Open network" }), run(Command::Connect(n.ssid.clone())))
            } else if n.auth.takes_password() {
                (tr("Password required"), Msg::Quick(QuickMsg::Password(n.ssid.clone())))
            } else {
                (tr("Password is asked by Windows"), Msg::Quick(QuickMsg::Settings(quick::NETWORKS_URI)))
            };
            let forget = n.saved.then(|| run(Command::Forget(n.ssid.clone())));
            let sub = if n.signal > 0 { format!("{status} · {}%", n.signal) } else { status.to_owned() };
            DetailRow {
                key: n.ssid.clone(),
                icon: Icon::Wifi,
                icon_dim: n.signal == 0,
                lock: n.secured,
                title: n.ssid.clone(),
                sub,
                selected: n.connected,
                check: false,
                msg: Some(msg),
                side: forget.map(|m| (tr("Forget"), m)),
            }
        })
        .collect()
}

fn device_rows(s: &QuickState) -> Vec<DetailRow> {
    s.devices
        .iter()
        .map(|d| {
            let mut sub = tr(if d.connected { "Connected" } else { "Not connected" }).to_owned();
            if let Some(level) = d.battery {
                sub = format!("{sub} · {} {level}%", tr("Battery"));
            }
            let toggle = d.switchable.then(|| {
                let label = tr(if d.connected { "Disconnect" } else { "Connect" });
                (label, run(Command::Device { id: d.id.clone(), connect: !d.connected }))
            });
            DetailRow {
                key: d.id.clone(),
                icon: Icon::Bluetooth,
                icon_dim: false,
                lock: false,
                title: d.name.clone(),
                sub,
                selected: d.connected,
                check: false,
                msg: None,
                side: toggle,
            }
        })
        .collect()
}

fn draw_detail_row(ui: &mut Ui<Msg>, row: &DetailRow, r: Rect) {
    let t = ui.theme();
    let title_style = TextStyle::new(12.0, 500);
    let sub_style = TextStyle::new(11.0, 400);
    let fill = if row.selected { t.accent_bg } else { t.fill };
    let border = if row.selected { t.accent_line_strong } else { t.line };

    let (main_r, side_r) = if let Some((label, _)) = &row.side {
        let sw = (ui.measure(label, &TextStyle::new(11.0, 400)).x + 18.0).clamp(58.0, 92.0);
        (
            Rect::new(r.x, r.y, (r.w - sw - 6.0).max(60.0), r.h),
            Some(Rect::new(r.right() - sw, r.y + 7.0, sw, r.h - 14.0)),
        )
    } else {
        (r, None)
    };

    let hovered = if let Some(msg) = &row.msg {
        let id = ui.make_id(&row.key);
        let mut spec = Spec::clickable(Role::ListItem, format!("{}: {}", row.title, row.sub), msg.clone());
        spec.selected = row.selected;
        let resp = ui.widget(id, main_r, spec);
        resp.hovered
    } else {
        let id = ui.make_id(&row.key);
        ui.a11y_text(id, Role::ListItem, &format!("{}: {}", row.title, row.sub), main_r);
        false
    };

    ui.fill(r, RADIUS_SM, if hovered && !row.selected { t.fill_hover } else { fill });
    ui.stroke(r, RADIUS_SM, 1.0, if hovered && !row.selected { t.accent_line } else { border });

    let ic_color = if row.selected {
        t.accent
    } else if row.icon_dim {
        t.text_dim
    } else {
        t.icon
    };
    lucide::draw(ui, row.icon, Rect::new(r.x + 10.0, r.y + (r.h - 16.0) / 2.0, 16.0, 16.0), 16.0, ic_color);

    let tx = r.x + 34.0;
    let check_pad = if row.check && row.selected { 26.0 } else { 8.0 };
    let right_limit = side_r.map_or(r.right() - check_pad, |sr| sr.x - 6.0);
    let tw = (right_limit - tx).max(0.0);

    if row.sub.is_empty() {
        draw_text(ui, &row.title, Rect::new(tx, r.y, tw, r.h), title_style, t.text, TextAlign::Start);
    } else {
        if row.lock {
            let measured = ui.measure(&row.title, &title_style).x.min((tw - 18.0).max(0.0));
            draw_text(
                ui,
                &row.title,
                Rect::new(tx, r.y + 5.0, measured + 2.0, 16.0),
                title_style,
                t.text,
                TextAlign::Start,
            );
            lucide::draw(ui, Icon::Lock, Rect::new(tx + measured + 5.0, r.y + 7.0, 12.0, 12.0), 12.0, t.text_dim);
        } else {
            draw_text(ui, &row.title, Rect::new(tx, r.y + 5.0, tw, 16.0), title_style, t.text, TextAlign::Start);
        }
        draw_text(ui, &row.sub, Rect::new(tx, r.y + 22.0, tw, 15.0), sub_style, t.text_dim, TextAlign::Start);
    }

    if row.check && row.selected {
        lucide::draw(
            ui,
            Icon::Check,
            Rect::new(r.right() - 26.0, r.y + (r.h - 16.0) / 2.0, 16.0, 16.0),
            16.0,
            t.accent,
        );
    }

    if let (Some((label, msg)), Some(sr)) = (&row.side, side_r) {
        chip_button(ui, &format!("{label}:{}", row.key), sr, None, label, msg.clone());
    }
}

fn password_page(ui: &mut Ui<Msg>, data: &QuickData, r: Rect) {
    let t = ui.theme();
    let x = r.x + PAD;
    let w = r.w - 2.0 * PAD;
    let mut y = subpage_header(ui, r, tr("Wi-Fi password"), View::Wifi);

    draw_text(ui, &data.ssid, Rect::new(x, y, w, 20.0), TextStyle::new(13.0, 600), t.text, TextAlign::Start);
    y += 28.0;

    let mut tb = data.password.clone();
    let field = Rect::new(x, y, w - 40.0, 34.0);
    let shown = data.show_password;
    let out = if shown {
        ui.text_field_at(field, tr("Password"), &mut tb, tr("Network password"))
    } else {
        ui.secret_field_at(field, tr("Password"), &mut tb, tr("Network password"))
    };
    if let Some(id) = out.response.id {
        ui.request_focus(id);
    }

    let eye_r = Rect::new(field.right() + 6.0, y, 34.0, 34.0);
    let eye_label = tr(if shown { "Hide password" } else { "Show password" });
    let eye_id = ui.make_id("show");
    let eye_resp =
        ui.widget(eye_id, eye_r, Spec::clickable(Role::Button, eye_label, Msg::Quick(QuickMsg::ShowPassword)));
    ui.fill(
        eye_r,
        RADIUS_SM,
        if eye_resp.pressed {
            t.hover
        } else if eye_resp.hovered {
            t.fill_hover
        } else {
            t.fill
        },
    );
    ui.stroke(eye_r, RADIUS_SM, 1.0, if eye_resp.hovered { t.accent_line } else { t.line });
    lucide::draw(ui, if shown { Icon::EyeOff } else { Icon::Eye }, eye_r, 16.0, t.text_dim);
    y += 44.0;

    primary_button(ui, "join", Rect::new(x, y, w, 36.0), tr("Connect"), Msg::Quick(QuickMsg::Join));
    y += 44.0;

    if let Some(err) = data.error {
        error_banner(ui, Rect::new(x, y, w, 28.0), tr(err));
    } else if data.busy {
        draw_text(
            ui,
            tr("Working…"),
            Rect::new(x, y, w, 22.0),
            TextStyle::new(11.0, 400),
            t.text_dim,
            TextAlign::Start,
        );
    }
}

fn detail_page(ui: &mut Ui<Msg>, data: &QuickData, r: Rect) {
    let t = ui.theme();
    let x = r.x + PAD;
    let w = r.w - 2.0 * PAD;
    let title = match data.view {
        View::Wifi => "Wi-Fi",
        View::Sound => tr("Sound output"),
        View::Projection => tr("Projection"),
        View::Power => tr("Power mode"),
        View::Bluetooth => "Bluetooth",
        View::Main | View::Password => "",
    };
    let mut y = subpage_header(ui, r, title, View::Main);
    let s = &data.state;

    if data.view == View::Wifi {
        let on = s.wifi.radio == Some(true);
        switch_card(ui, Rect::new(x, y, w, 46.0), "Wi-Fi", Radio::Wifi, on);
        y += 56.0;
        if !on {
            draw_text(
                ui,
                tr("Wi-Fi is turned off"),
                Rect::new(x, y + 6.0, w, 30.0),
                TextStyle::new(12.0, 400),
                t.text_dim,
                TextAlign::Center,
            );
        } else {
            if s.wifi.denied {
                let banner = Rect::new(x, y, w, 68.0);
                ui.fill(banner, RADIUS_SM, t.accent_bg);
                ui.stroke(banner, RADIUS_SM, 1.0, t.accent_line);
                draw_text(
                    ui,
                    tr("Allow location access"),
                    Rect::new(x + 10.0, y + 6.0, w - 20.0, 16.0),
                    TextStyle::new(12.0, 600),
                    t.text,
                    TextAlign::Start,
                );
                draw_text(
                    ui,
                    tr("Windows hides networks without it"),
                    Rect::new(x + 10.0, y + 22.0, w - 20.0, 14.0),
                    TextStyle::new(11.0, 400),
                    t.text_dim,
                    TextAlign::Start,
                );
                let btn_w =
                    (ui.measure(tr("Allow location access"), &TextStyle::new(11.0, 400)).x + 20.0).min(w - 20.0);
                chip_button(
                    ui,
                    "location",
                    Rect::new(x + 10.0, y + 40.0, btn_w, 22.0),
                    None,
                    tr("Allow location access"),
                    Msg::Quick(QuickMsg::Settings(quick::LOCATION_URI)),
                );
                y += 76.0;
            }
            let rows = wifi_rows(s);
            let per_page = if s.wifi.denied { 4 } else { DETAIL_ROWS_PER_PAGE };
            if rows.is_empty() {
                draw_text(
                    ui,
                    tr("No networks found"),
                    Rect::new(x, y + 6.0, w, 28.0),
                    TextStyle::new(12.0, 400),
                    t.text_dim,
                    TextAlign::Center,
                );
            } else {
                for row in quick::page_of(&rows, data.page, per_page) {
                    draw_detail_row(ui, row, Rect::new(x, y, w, 42.0));
                    y += 48.0;
                }
                if quick::page_count(rows.len(), per_page) > 1 {
                    pager_dots(ui, data, r, y + 2.0, rows.len(), per_page);
                }
            }
        }
        let fy = r.bottom() - PAD - 38.0;
        ui.fill(Rect::new(x, fy, w, 1.0), 0.0, t.line);
        let ref_w = (15.0 + 6.0 + ui.measure(tr("Refresh"), &TextStyle::new(11.0, 400)).x + 20.0).min(120.0);
        chip_button(
            ui,
            "scan",
            Rect::new(x, fy + 9.0, ref_w, 29.0),
            Some(Icon::Refresh),
            tr("Refresh"),
            run(Command::Refresh),
        );
        let set_label = tr("More Wi-Fi settings");
        let set_w =
            (15.0 + 6.0 + ui.measure(set_label, &TextStyle::new(11.0, 400)).x + 20.0).min(w - ref_w - 8.0 - 37.0);
        icon_button(
            ui,
            "speed-test",
            Rect::new(x + ref_w + 4.0, fy + 9.0, 29.0, 29.0),
            Icon::Gauge,
            tr("Test speed"),
            Msg::Open(super::view::PanelKind::Network),
        );
        chip_button(
            ui,
            "wifi-settings",
            Rect::new(x + w - set_w, fy + 9.0, set_w, 29.0),
            Some(Icon::Sliders),
            set_label,
            Msg::Quick(QuickMsg::Settings(quick::NETWORKS_URI)),
        );
        if let Some(err) = data.error {
            error_banner(ui, Rect::new(x, fy - 28.0, w, 22.0), tr(err));
        }
        return;
    }

    if data.view == View::Bluetooth {
        let on = s.bluetooth == Some(true);
        switch_card(ui, Rect::new(x, y, w, 46.0), "Bluetooth", Radio::Bluetooth, on);
        y += 56.0;
        if !on {
            draw_text(
                ui,
                tr("Bluetooth is off"),
                Rect::new(x, y + 6.0, w, 30.0),
                TextStyle::new(12.0, 400),
                t.text_dim,
                TextAlign::Center,
            );
        } else {
            let rows = device_rows(s);
            if rows.is_empty() && data.loaded {
                draw_text(
                    ui,
                    tr("No paired devices"),
                    Rect::new(x, y + 6.0, w, 28.0),
                    TextStyle::new(12.0, 400),
                    t.text_dim,
                    TextAlign::Center,
                );
            } else {
                for row in quick::page_of(&rows, data.page, DETAIL_ROWS_PER_PAGE) {
                    draw_detail_row(ui, row, Rect::new(x, y, w, 42.0));
                    y += 48.0;
                }
                if quick::page_count(rows.len(), DETAIL_ROWS_PER_PAGE) > 1 {
                    pager_dots(ui, data, r, y + 2.0, rows.len(), DETAIL_ROWS_PER_PAGE);
                }
            }
        }
        let fy = r.bottom() - PAD - 38.0;
        ui.fill(Rect::new(x, fy, w, 1.0), 0.0, t.line);
        let set_label = tr("Bluetooth settings");
        let set_w = (15.0 + 6.0 + ui.measure(set_label, &TextStyle::new(11.0, 400)).x + 20.0).min(w);
        chip_button(
            ui,
            "bt-settings",
            Rect::new(x + w - set_w, fy + 9.0, set_w, 29.0),
            Some(Icon::Sliders),
            set_label,
            Msg::Quick(QuickMsg::Settings(quick::BLUETOOTH_URI)),
        );
        if let Some(err) = data.error {
            error_banner(ui, Rect::new(x, fy - 28.0, w, 22.0), tr(err));
        }
        return;
    }

    let rows: Vec<DetailRow> = match data.view {
        View::Sound => s
            .outputs
            .iter()
            .map(|o| DetailRow {
                key: o.id.clone(),
                icon: Icon::Volume,
                icon_dim: false,
                lock: false,
                title: o.name.clone(),
                sub: String::new(),
                selected: o.current,
                check: true,
                msg: Some(run(Command::Output(o.id.clone()))),
                side: None,
            })
            .collect(),
        View::Projection => quick::Projection::ALL
            .into_iter()
            .map(|p| DetailRow {
                key: p.label().into(),
                icon: Icon::Monitor,
                icon_dim: false,
                lock: false,
                title: tr(p.label()).to_owned(),
                sub: String::new(),
                selected: s.projection == Some(p),
                check: true,
                msg: Some(run(Command::Project(p))),
                side: None,
            })
            .collect(),
        View::Power => quick::PowerMode::ALL
            .into_iter()
            .map(|p| DetailRow {
                key: p.label().into(),
                icon: Icon::Zap,
                icon_dim: false,
                lock: false,
                title: tr(p.label()).to_owned(),
                sub: String::new(),
                selected: s.power == Some(p),
                check: true,
                msg: Some(run(Command::Power(p))),
                side: None,
            })
            .collect(),
        View::Main | View::Wifi | View::Bluetooth | View::Password => Vec::new(),
    };
    for row in quick::page_of(&rows, data.page, DETAIL_ROWS_PER_PAGE) {
        draw_detail_row(ui, row, Rect::new(x, y, w, 42.0));
        y += 48.0;
    }
    if quick::page_count(rows.len(), DETAIL_ROWS_PER_PAGE) > 1 {
        pager_dots(ui, data, r, y + 2.0, rows.len(), DETAIL_ROWS_PER_PAGE);
    }
    if data.view == View::Sound {
        let fy = r.bottom() - PAD - 38.0;
        ui.fill(Rect::new(x, fy, w, 1.0), 0.0, t.line);
        let label = tr("Open sound settings");
        let bw = (15.0 + 6.0 + ui.measure(label, &TextStyle::new(11.0, 400)).x + 20.0).min(w);
        chip_button(
            ui,
            "sound-settings",
            Rect::new(x + w - bw, fy + 9.0, bw, 29.0),
            Some(Icon::Sliders),
            label,
            Msg::Quick(QuickMsg::Settings("ms-settings:sound")),
        );
    }
    if let Some(err) = data.error {
        error_banner(ui, Rect::new(x, r.bottom() - PAD - 24.0, w, 24.0), tr(err));
    }
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    data.quick.pages.set(1);
    match data.quick.view {
        View::Main => main_view(ui, data, r),
        View::Password => password_page(ui, &data.quick, r),
        _ => detail_page(ui, &data.quick, r),
    }
}

pub fn size_dip(data: &BarData) -> (i32, i32) {
    let q = &data.quick;
    let s = &q.state;
    let h = match q.view {
        View::Main => {
            let tiles = quick::tiles(s);
            let pages = quick::page_count(tiles.len(), TILES_PER_PAGE);
            let pager = if pages > 1 { 6.0 + PAGER_H } else { 0.0 };
            let sliders = usize::from(data.system.volume.is_some()) + s.displays.len().min(MAX_DISPLAYS);
            let sliders_h =
                if sliders > 0 { GAP + sliders as f32 * SLIDER_H + (sliders - 1) as f32 * SLIDER_GAP } else { 0.0 };
            let err_h = if q.error.is_some() { 32.0 } else { 0.0 };
            PAD + TILES_H + pager + sliders_h + err_h + GAP + FOOTER_H + PAD
        }
        View::Password => {
            let err_h = if q.error.is_some() || q.busy { 36.0 } else { 0.0 };
            PAD + 46.0 + 28.0 + 44.0 + 36.0 + err_h + PAD
        }
        View::Wifi => {
            let on = s.wifi.radio == Some(true);
            let body = if !on {
                44.0
            } else {
                let denied = if s.wifi.denied { 76.0 } else { 0.0 };
                let per_page = if s.wifi.denied { 4 } else { DETAIL_ROWS_PER_PAGE };
                let count = s.wifi.networks.len().min(per_page);
                let rows = if count == 0 { 40.0 } else { count as f32 * 48.0 };
                let pager = if quick::page_count(s.wifi.networks.len(), per_page) > 1 { PAGER_H + 8.0 } else { 0.0 };
                denied + rows + pager
            };
            let err_h = if q.error.is_some() { 30.0 } else { 0.0 };
            PAD + 46.0 + 56.0 + body + err_h + 38.0 + PAD
        }
        View::Bluetooth => {
            let on = s.bluetooth == Some(true);
            let body = if !on {
                44.0
            } else {
                let count = s.devices.len().min(DETAIL_ROWS_PER_PAGE);
                let rows = if count == 0 { 40.0 } else { count as f32 * 48.0 };
                let pager =
                    if quick::page_count(s.devices.len(), DETAIL_ROWS_PER_PAGE) > 1 { PAGER_H + 8.0 } else { 0.0 };
                rows + pager
            };
            let err_h = if q.error.is_some() { 30.0 } else { 0.0 };
            PAD + 46.0 + 56.0 + body + err_h + 38.0 + PAD
        }
        View::Sound => {
            let count = s.outputs.len().min(DETAIL_ROWS_PER_PAGE);
            let rows = if count == 0 { 40.0 } else { count as f32 * 48.0 };
            let pager = if quick::page_count(s.outputs.len(), DETAIL_ROWS_PER_PAGE) > 1 { PAGER_H + 8.0 } else { 0.0 };
            let err_h = if q.error.is_some() { 30.0 } else { 0.0 };
            PAD + 46.0 + rows + pager + err_h + 38.0 + PAD
        }
        View::Projection | View::Power => {
            let count = if q.view == View::Projection { 4 } else { 3 };
            let err_h = if q.error.is_some() { 30.0 } else { 0.0 };
            PAD + 46.0 + count as f32 * 48.0 + err_h + PAD
        }
    };
    (360, h.ceil() as i32)
}

fn unique_layouts(data: &BarData) -> Vec<(u64, &str)> {
    let mut out: Vec<(u64, &str)> = Vec::new();
    for (hkl, code) in &data.system.layouts {
        let label = layout_label(code);
        if let Some(pos) = out.iter().position(|(_, existing)| *existing == label) {
            if code == &data.system.layout {
                out[pos] = (*hkl, label);
            }
        } else {
            out.push((*hkl, label));
        }
    }
    out
}

pub fn keyboard_size_dip(data: &BarData) -> (i32, i32) {
    let count = unique_layouts(data).len().clamp(1, 8) as i32;
    (160, count * 34 + 10)
}

pub fn keyboard_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let pad = 6.0;
    let inner = Rect::new(r.x + pad, r.y + pad, (r.w - 2.0 * pad).max(0.0), (r.h - 2.0 * pad).max(0.0));
    let layouts = unique_layouts(data);
    if layouts.is_empty() {
        draw_text(ui, tr("No layout data"), inner, t.font_body, t.text_dim, TextAlign::Start);
        return;
    }
    let current = layout_label(&data.system.layout);
    for (i, (hkl, label)) in layouts.into_iter().take(8).enumerate() {
        let row = Rect::new(inner.x, inner.y + i as f32 * 34.0, inner.w, 32.0);
        let is_current = label == current;
        let id = ui.make_id(&("layout", hkl));
        let mut spec = Spec::clickable(Role::Button, label, Msg::Layout(hkl));
        spec.selected = is_current;
        let resp = ui.widget(id, row, spec);
        if is_current {
            ui.fill(row, t.radius_md, t.accent_bg);
        } else if resp.pressed {
            ui.fill(row, t.radius_md, t.surface_pressed);
        } else if resp.hovered {
            ui.fill(row, t.radius_md, t.hover);
        }
        draw_text(
            ui,
            label,
            Rect::new(row.x + 10.0, row.y, (row.w - 20.0).max(0.0), row.h),
            t.font_body,
            t.text,
            TextAlign::Start,
        );
    }
}

pub fn sample() -> QuickData {
    use echo_core::quick::{Display, Network, Output, PowerMode, Projection, Wifi};
    use echo_core::quick_net::{Auth, BtDevice};
    let network = |ssid: &str, signal, saved, connected| {
        let auth = Auth::Wpa2 { tkip: false };
        Network { ssid: ssid.into(), signal, secured: true, connected, saved, auth }
    };
    let device = |name: &str, connected, battery, switchable| BtDevice {
        id: name.into(),
        name: name.into(),
        connected,
        battery,
        switchable,
    };
    QuickData {
        state: QuickState {
            wifi: Wifi {
                radio: Some(true),
                denied: false,
                networks: vec![
                    network("Home 5G", 92, true, true),
                    network("Office", 71, true, false),
                    network("Cafe", 48, false, false),
                ],
            },
            bluetooth: Some(true),
            devices: vec![
                device("Headphones", true, Some(80), true),
                device("Mouse", true, Some(45), false),
                device("Kitchen speaker", false, None, true),
            ],
            hotspot: Some(false),
            displays: vec![
                Display { id: "lcd".into(), name: String::new(), level: 70 },
                Display { id: "ddc:1".into(), name: "Monitor".into(), level: 45 },
            ],
            hdr: Some(false),
            outputs: vec![Output { id: "a".into(), name: "Speakers".into(), current: true }],
            power: Some(PowerMode::Balanced),
            projection: Some(Projection::Extend),
            dark: Some(true),
        },
        loaded: true,
        ..QuickData::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    fn actions(data: &BarData) -> Vec<Msg> {
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::<Msg>::new();
        let (w, h) = size_dip(data);
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| panel(ui, data, bounds));
        let hits = &session.frame().hits;
        assert!(hits.iter().all(|hit| hit.rect.right() <= bounds.w && hit.rect.bottom() <= bounds.h));
        hits.iter().filter_map(|hit| hit.action.clone()).collect()
    }

    #[test]
    fn tiles_and_pages_emit_commands() {
        let mut data = super::super::render::sample_data();
        data.quick = sample();
        let main = actions(&data);
        assert!(main.contains(&run(Command::SetRadio(Radio::Wifi, false))));
        assert!(main.contains(&Msg::Quick(QuickMsg::Open(View::Wifi))));
        assert!(main.contains(&run(Command::SetRadio(Radio::Bluetooth, false))));
        assert!(main.contains(&Msg::Quick(QuickMsg::Open(View::Bluetooth))));
        assert!(main.contains(&run(Command::Airplane(true))));
        assert!(main.contains(&Msg::Quick(QuickMsg::Page(1))));
        assert!(main.contains(&Msg::Quick(QuickMsg::SystemQuickSettings)));
        data.quick.open(View::Wifi);
        let wifi = actions(&data);
        assert!(wifi.contains(&run(Command::Disconnect)));
        assert!(wifi.contains(&Msg::Quick(QuickMsg::Password("Cafe".into()))));
    }

    #[test]
    fn brightness_slider_moves_at_once() {
        let mut data = sample();
        let Some(Msg::Quick(QuickMsg::Run(command))) = slider_msg(&data.state, &brightness_name(1), 33) else {
            panic!("no command");
        };
        assert_eq!(command, Command::Brightness { display: "ddc:1".into(), level: 33 });
        data.started(&command, 2);
        assert!(!data.busy);
        let mut stale = data.state.clone();
        stale.displays[1].level = 90;
        let update = |state: &QuickState, seq| Update { state: state.clone(), error: None, seq, airplane_prior: None };
        data.receive(update(&stale, 1));
        assert_eq!(data.state.displays[1].level, 33);
        data.dragging = true;
        data.receive(update(&stale, 2));
        assert_eq!(data.state.displays[1].level, 33);
        data.dragging = false;
        data.receive(update(&stale, 2));
        assert_eq!(data.state.displays[1].level, 90);
        assert_eq!(slider_msg(&data.state, tr("Volume"), 5), Some(Msg::SetVolume(5)));
        assert_eq!(slider_msg(&data.state, "Other", 5), None);
    }

    #[test]
    fn only_several_displays_are_marked() {
        let texts = |data: &BarData| {
            let mut canvas = RecordingCanvas::new();
            let (w, h) = size_dip(data);
            let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
            let mut session = Session::<Msg>::new();
            session
                .paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| panel(ui, data, bounds));
            let names = session
                .frame()
                .hits
                .iter()
                .filter(|h| h.role == Role::Slider)
                .map(|h| h.name.clone())
                .collect::<Vec<_>>();
            (format!("{:?}", canvas.ops), names, h)
        };
        let mut data = super::super::render::sample_data();
        data.system.volume = None;
        data.quick = sample();
        let (two, names, tall) = texts(&data);
        assert!(two.contains(tr("Built-in display")) && two.contains("\"Monitor\""), "{two}");
        assert_eq!(names, [brightness_name(0), brightness_name(1)]);
        data.quick.state.displays.remove(0);
        let (one, names, short) = texts(&data);
        assert!(!one.contains("\"Monitor\""), "{one}");
        assert_eq!(names, [brightness_name(0)]);
        assert_eq!((tall - short) as f32, SLIDER_H + SLIDER_GAP);
    }

    #[test]
    fn keys_move_the_focused_slider() {
        let mut data = sample();
        let press = |k| KeyPress::plain(k);
        assert_eq!(data.key(press(Key::Right), Some(50.0)), None);
        data.focus = Some(tr("Volume").into());
        assert_eq!(data.key(press(Key::Right), Some(50.0)), Some(Msg::SetVolume(51)));
        assert_eq!(data.key(press(Key::PageDown), Some(5.0)), Some(Msg::SetVolume(0)));
        assert_eq!(data.key(press(Key::End), Some(5.0)), Some(Msg::SetVolume(100)));
        data.focus = Some(brightness_name(0));
        let level = |level| run(Command::Brightness { display: "lcd".into(), level });
        assert_eq!(data.key(press(Key::Home), None), Some(level(0)));
        assert_eq!(data.key(press(Key::PageUp), None), Some(level(80)));
    }

    #[test]
    fn denied_state_lists_saved_networks_with_connect_and_forget() {
        use echo_core::quick::{Network, Wifi};
        let saved = |ssid: &str, signal, connected| Network {
            ssid: ssid.into(),
            signal,
            secured: false,
            connected,
            saved: true,
            auth: Default::default(),
        };
        let mut data = super::super::render::sample_data();
        data.quick = sample();
        data.quick.state.wifi = Wifi {
            radio: Some(true),
            denied: true,
            networks: vec![
                saved("Home 5G", 60, true),
                saved("Office", 0, false),
                saved("Studio", 0, false),
                saved("Workshop", 0, false),
                saved("Guest", 0, false),
                saved("Library", 0, false),
            ],
        };
        let rows = wifi_rows(&data.quick.state);
        assert_eq!(rows[0].sub, format!("{} · 60%", tr("Connected — click to disconnect")));
        assert_eq!(rows[1].sub, tr("Saved"));
        assert!(rows[1].icon_dim && !rows[1].sub.contains("0%"));

        data.quick.open(View::Wifi);
        let page1 = actions(&data);
        assert!(page1.contains(&Msg::Quick(QuickMsg::Settings(quick::LOCATION_URI))));
        assert!(page1.contains(&run(Command::Disconnect)));
        assert!(page1.contains(&run(Command::Forget("Home 5G".into()))));
        for ssid in ["Office", "Studio", "Workshop"] {
            assert!(page1.contains(&run(Command::Connect(ssid.into()))));
            assert!(page1.contains(&run(Command::Forget(ssid.into()))));
        }
        assert!(page1.contains(&Msg::Quick(QuickMsg::Page(1))));
        assert!(!page1.iter().any(|m| matches!(m, Msg::Quick(QuickMsg::Password(_)))));

        data.quick.go_to(1);
        let page2 = actions(&data);
        for ssid in ["Guest", "Library"] {
            assert!(page2.contains(&run(Command::Connect(ssid.into()))));
            assert!(page2.contains(&run(Command::Forget(ssid.into()))));
        }
    }

    #[test]
    fn password_page_types_joins_and_returns() {
        let mut data = super::super::render::sample_data();
        data.quick = sample();
        data.quick.open(View::Wifi);
        let wifi = actions(&data);
        assert!(wifi.contains(&Msg::Quick(QuickMsg::Password("Cafe".into()))));
        assert!(wifi.contains(&run(Command::Forget("Office".into()))));
        data.quick.ask_password("Cafe".into());
        data.quick.typed("secret");
        assert_eq!(data.quick.join(), None);
        assert!(data.quick.error.is_some());
        data.quick.typed("12");
        let command = data.quick.join().unwrap();
        assert!(!format!("{command:?}").contains("secret12"));
        assert!(actions(&data).contains(&Msg::Quick(QuickMsg::Join)));
        data.quick.started(&command, 5);
        assert_eq!(data.quick.join(), None);
        let mut update = Update { state: data.quick.state.clone(), error: None, seq: 4, airplane_prior: None };
        data.quick.receive(update);
        assert_eq!((data.quick.view, data.quick.busy), (View::Password, true));
        update = Update { state: data.quick.state.clone(), error: Some("no"), seq: 5, airplane_prior: None };
        data.quick.receive(update);
        assert_eq!((data.quick.view, data.quick.error), (View::Password, Some("no")));
        let command = data.quick.join().unwrap();
        data.quick.started(&command, 6);
        data.quick.receive(Update { state: data.quick.state.clone(), error: None, seq: 6, airplane_prior: None });
        assert_eq!((data.quick.view, data.quick.password.text()), (View::Wifi, ""));
    }

    #[test]
    fn bluetooth_page_switches_what_windows_allows() {
        let mut data = super::super::render::sample_data();
        data.quick = sample();
        data.quick.open(View::Bluetooth);
        let got = actions(&data);
        assert!(got.contains(&run(Command::Device { id: "Kitchen speaker".into(), connect: true })));
        assert!(got.contains(&run(Command::Device { id: "Headphones".into(), connect: false })));
        assert!(!got
            .iter()
            .any(|m| matches!(m, Msg::Quick(QuickMsg::Run(Command::Device { id, .. })) if id == "Mouse")));
        assert!(got.contains(&Msg::Quick(QuickMsg::Settings(quick::BLUETOOTH_URI))));
    }

    #[test]
    fn keyboard_popup_deduplicates_and_emits_layout() {
        let mut data = super::super::render::sample_data();
        data.system.layouts.push((0x0409, "EN".into()));
        let (w, h) = keyboard_size_dip(&data);
        assert_eq!((w, h), (160, 78));
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::<Msg>::new();
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            keyboard_panel(ui, &data, bounds)
        });
        let acts: Vec<_> = session.frame().hits.iter().filter_map(|hit| hit.action.clone()).collect();
        assert_eq!(acts, vec![Msg::Layout(0x0422), Msg::Layout(0x0409)]);
    }

    #[test]
    fn quick_volume_icon_shows_off_at_zero_and_dims_only_when_muted() {
        assert_eq!(volume_icon(0.0, false), (Icon::VolumeOff, false));
        assert_eq!(volume_icon(0.004, false), (Icon::VolumeOff, false));
        assert_eq!(volume_icon(0.0, true), (Icon::VolumeOff, true));
        assert_eq!(volume_icon(0.2, false), (Icon::Speaker(1), false));
        assert_eq!(volume_icon(0.64, false), (Icon::Speaker(2), false));
        assert_eq!(volume_icon(0.64, true), (Icon::VolumeOff, true));
    }
}
