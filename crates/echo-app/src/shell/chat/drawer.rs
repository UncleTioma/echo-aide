//! The companion panel, as in the old Echo: a full-window drawer behind the edge arrows, or the view
//! a tile of the empty chat opens in place of the feed. Tab strip, close button, one tab's content.

use super::icons::{GAMEPAD, MAP_PIN};
use super::style::{self, hex, text, Palette, CODE, COINS};
use super::tabs::PanelMsg;
use super::view::{ChatData, ChatView, Msg};
use crate::shell::widgets::SideTab;
use echo_core::{chat::panels, i18n::tr, textbox::TextBox, widgets::Rates};
use echo_ui::{Color, Point, Rect, Role, ScrollModel, SelectState, Spec, Ui};

pub const LEFT: [&str; 3] = ["calculator", "map", "sudoku"];
pub const RIGHT: [&str; 3] = ["currency", "news", "weather"];
const HEADER: f32 = 54.0;

/// A tab of the panel. Map and Sudoku have no widget yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTab {
    Widget(SideTab),
    Map,
    Sudoku,
    Screen,
}

impl PanelTab {
    pub fn from_id(id: &str) -> Option<PanelTab> {
        let tab = match id {
            "filesearch" => SideTab::Files,
            "timer" => SideTab::Timer,
            "weather" => SideTab::Weather,
            "news" => SideTab::News,
            "currency" => SideTab::Currency,
            "hardware" => SideTab::Hardware,
            "calculator" => SideTab::Calculator,
            "projects" => SideTab::Projects,
            "ipcalc" => SideTab::IpCalc,
            "password" => SideTab::Password,
            "workflows" => SideTab::Workflows,
            "map" => return Some(PanelTab::Map),
            "sudoku" => return Some(PanelTab::Sudoku),
            "screen" => return Some(PanelTab::Screen),
            _ => return None,
        };
        Some(PanelTab::Widget(tab))
    }

    /// The live widget's key, for tabs that have one.
    pub fn widget(self) -> Option<SideTab> {
        match self {
            PanelTab::Widget(tab) => Some(tab),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PanelTab::Map => tr("Map"),
            PanelTab::Sudoku => tr("Sudoku"),
            PanelTab::Screen => tr("Screen"),
            // The old names where they differ from the widget's own.
            PanelTab::Widget(tab) => match tab {
                SideTab::Currency => tr("Currencies"),
                SideTab::Hardware => tr("Hardware"),
                SideTab::Timer | SideTab::Stopwatch => tr("Timers"),
                SideTab::Workflows => tr("Aliases"),
                other => other.label(),
            },
        }
    }

    /// Icon and its colour on the active tab.
    fn look(self) -> (char, u32) {
        match self {
            PanelTab::Map => (MAP_PIN, 0x34d399),
            PanelTab::Sudoku => (GAMEPAD, 0xe879f9),
            PanelTab::Screen => ('\u{E722}', 0x22d3ee),
            PanelTab::Widget(tab) => match tab {
                SideTab::Calculator => ('\u{E8EF}', 0x34d399),
                SideTab::Currency => (COINS, 0xfbbf24),
                SideTab::Hardware => ('\u{E950}', 0x22d3ee),
                SideTab::Timer | SideTab::Stopwatch => ('\u{E823}', 0xc084fc),
                SideTab::Files => ('\u{E721}', 0x38bdf8),
                SideTab::Projects => (CODE, 0x22d3ee),
                SideTab::Weather => ('\u{E706}', 0xfacc15),
                SideTab::Workflows => ('\u{E945}', 0xfbbf24),
                SideTab::News => ('\u{E8A1}', 0xfb923c),
                SideTab::IpCalc => ('\u{E968}', 0x60a5fa),
                SideTab::Password => ('\u{E8D7}', 0x2dd4bf),
            },
        }
    }
}

/// Fill and border of an open side's arrow.
pub fn accent(tab: PanelTab) -> (Color, Color) {
    let (fill, border) = match tab {
        PanelTab::Map => (0x059669, 0x34d399),
        PanelTab::Sudoku => (0xc026d3, 0xe879f9),
        PanelTab::Screen => (0x0891b2, 0x22d3ee),
        PanelTab::Widget(tab) => match tab {
            SideTab::Calculator => (0x059669, 0x34d399),
            SideTab::Currency | SideTab::Workflows => (0xd97706, 0xfbbf24),
            SideTab::Hardware | SideTab::Projects => (0x0891b2, 0x22d3ee),
            SideTab::Files => (0x0284c7, 0x38bdf8),
            SideTab::Weather => (0xca8a04, 0xfacc15),
            SideTab::Timer | SideTab::Stopwatch => (0x9333ea, 0xc084fc),
            SideTab::News => (0xea580c, 0xfb923c),
            SideTab::IpCalc => (0x2563eb, 0x60a5fa),
            SideTab::Password => (0x0d9488, 0x2dd4bf),
        },
    };
    (hex(fill), hex(border))
}

/// What the panel keeps between frames.
pub struct Panel {
    /// Opened from a tile: under the bar, with every companion tab.
    pub companion: bool,
    pub left: Vec<&'static str>,
    pub right: Vec<&'static str>,
    pub all: Vec<&'static str>,
    pub scroll: ScrollModel,
    /// Height of the last painted content.
    pub content_h: f32,
    pub amount: TextBox,
    pub crypto_amount: TextBox,
    pub crypto: bool,
    pub from: SelectState,
    pub to: SelectState,
    /// The last rates that arrived, fiat and crypto: shown while newer ones load.
    pub rates: [Option<Rates>; 2],
    pub news_query: TextBox,
    pub city: TextBox,
    pub default_city: String,
    pub recent: Vec<String>,
    pub currency_pair: [(String, String); 2],
    /// Local date, `YYYY-MM-DD`.
    pub today: String,
    pub screen: super::screen_tab::State,
}

impl Default for Panel {
    fn default() -> Self {
        let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
        let recent = if uk {
            ["Львів", "Одеса", "Харків", "Дніпро"]
        } else {
            ["Lviv", "Odesa", "Kharkiv", "Dnipro"]
        };
        let amount = |s: &str| TextBox::from_text(s);
        Panel {
            companion: false,
            left: LEFT.to_vec(),
            right: RIGHT.to_vec(),
            all: panels::TAB_IDS.to_vec(),
            scroll: ScrollModel::default(),
            content_h: 0.0,
            amount: amount("100"),
            crypto_amount: amount("1"),
            crypto: false,
            from: SelectState::default(),
            to: SelectState::default(),
            rates: [None, None],
            news_query: TextBox::new(),
            city: TextBox::new(),
            default_city: "Kyiv".into(),
            recent: recent.iter().map(|c| (*c).to_owned()).collect(),
            currency_pair: [("USD".into(), "UAH".into()), ("BTC".into(), "USD".into())],
            today: String::new(),
            screen: Default::default(),
        }
    }
}

impl Panel {
    pub fn configure(&mut self, s: &echo_core::settings::Settings) {
        self.left = panels::tab_list(&s.widgets_left, &LEFT);
        self.right = panels::tab_list(&s.widgets_right, &RIGHT);
        self.all = panels::tab_list(&s.enabled_companion_tabs, &panels::TAB_IDS);
        // The old Echo kept "Screen" in its bottom drawer; here it joins the right one.
        if s.widgets_bottom.iter().any(|id| id == "screen") {
            if !self.left.contains(&"screen") && !self.right.contains(&"screen") {
                self.right.push("screen");
            }
            if !self.all.contains(&"screen") {
                self.all.insert(0, "screen");
            }
        }
        self.default_city.clone_from(&s.default_city);
        let pair = |a: &str, b: &str| (a.to_uppercase(), b.to_uppercase());
        self.currency_pair = [pair(&s.currency_base, &s.currency_quote), pair(&s.crypto_coin, &s.crypto_quote)];
    }

    pub fn tabs(&self, left: bool) -> Vec<PanelTab> {
        let ids = if self.companion {
            &self.all
        } else if left {
            &self.left
        } else {
            &self.right
        };
        ids.iter().filter_map(|id| PanelTab::from_id(id)).collect()
    }
}

/// What the panel asks of the window after painting.
#[derive(Default)]
pub struct Outcome {
    pub calc: Option<String>,
    pub find: Option<String>,
    pub todo: Vec<PanelMsg>,
    pub sudoku_changed: bool,
    pub map_geocode: Option<String>,
    pub map_tiles: Vec<echo_core::widgets::map::TileKey>,
    pub open_url: Option<String>,
    /// The content's height changed: paint once more.
    pub again: bool,
}

impl ChatView {
    pub(super) fn paint_drawer(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        data: &ChatData<'_>,
        tab: PanelTab,
        rect: Rect,
        bounds: Rect,
    ) -> Outcome {
        let p = Palette::of(ui.theme());
        let mut out = Outcome::default();
        ui.block(rect, "drawer");
        ui.fill(rect, 16.0, p.surface1);
        ui.fill(Rect::new(rect.x, rect.y, rect.w, HEADER), 16.0, p.tint(0.02));
        ui.stroke(rect, 16.0, 1.0, p.tint(0.12));
        self.paint_tab_strip(ui, tab, rect);
        let close = Rect::new(rect.right() - 42.0, rect.y + 13.0, 28.0, 28.0);
        let name = if self.panel.companion { tr("Close widget panel (Esc)") } else { tr("Close panel (Esc)") };
        style::icon(ui, "drawer-close", close, '\u{E8BB}', 16.0, name, Msg::Panel(PanelMsg::Close));
        ui.fill(Rect::new(rect.x, rect.y + HEADER, rect.w, 1.0), 0.0, p.tint(0.1));
        let body = Rect::new(rect.x, rect.y + HEADER + 1.0, rect.w, (rect.h - HEADER - 2.0).max(0.0));
        self.paint_tab(ui, data, tab, body, bounds, &mut out);
        out
    }

    /// The tabs; when they do not all fit, the strip slides to keep the active one in view.
    fn paint_tab_strip(&mut self, ui: &mut Ui<'_, Msg>, tab: PanelTab, rect: Rect) {
        let p = Palette::of(ui.theme());
        let style_ = text(12.0, 500);
        let tabs = self.panel.tabs(self.side_left);
        let widths: Vec<f32> = tabs.iter().map(|t| style::width_of(ui, t.label(), style_) + 40.0).collect();
        let strip = Rect::new(rect.x + 14.0, rect.y + 13.0, rect.w - 64.0, 29.0);
        let end: f32 = tabs.iter().zip(&widths).take_while(|(t, _)| **t != tab).map(|(_, w)| w + 4.0).sum();
        let own = tabs.iter().position(|t| *t == tab).map_or(0.0, |i| widths[i]);
        let mut x = strip.x - (end + own - strip.w).max(0.0);
        ui.clip(strip, 0.0, |ui| {
            for (item, w) in tabs.into_iter().zip(widths) {
                let at = Rect::new(x, strip.y, w, strip.h);
                x += w + 4.0;
                let id = ui.make_id(&item.label());
                let mut spec = Spec::clickable(Role::Button, item.label(), Msg::Panel(PanelMsg::Tab(item)));
                spec.selected = item == tab;
                let r = ui.widget(id, at, spec);
                let active = item == tab;
                if active || r.hovered {
                    ui.fill(at, 12.0, p.tint(if active { 0.15 } else { 0.05 }));
                }
                if active {
                    ui.stroke(at, 12.0, 1.0, p.tint(0.1));
                }
                let (glyph, color) = item.look();
                let color = if active { hex(color) } else { p.ink4 };
                style::glyph(ui, glyph, Point::new(at.x + 17.5, at.center().y), 14.0, color);
                let label = Rect::new(at.x + 30.0, at.y, w - 32.0, at.h);
                style::label(ui, item.label(), label, style_, if active { p.ink1 } else { p.ink4 });
                style::focus_ring(ui, &r, 12.0);
            }
        });
    }
}
