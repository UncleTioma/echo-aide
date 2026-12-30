//! What each panel tab shows. Calculator, currency, weather and news are laid out as in the old
//! Echo; the other tabs show their live widget card.

use super::card;
use super::drawer::{Outcome, PanelTab};
use super::icons::ARROW_RIGHT;
use super::style::{self, hex, mono, text, Palette, COINS};
use super::view::{ChatData, ChatView, Msg};
use crate::shell::widgets::SideTab;
use echo_core::{
    chat::panels,
    i18n::{language, tr, Language},
    widgets::{Load, Widget},
};
use echo_ui::{Point, Rect, Response, Ui};

const FIAT: [&str; 14] =
    ["USD", "EUR", "UAH", "PLN", "GBP", "CHF", "JPY", "CAD", "AUD", "CZK", "SEK", "NOK", "TRY", "CNY"];
const CRYPTO: [&str; 14] =
    ["BTC", "ETH", "SOL", "BNB", "XRP", "DOGE", "TON", "USDT", "ADA", "LTC", "AVAX", "DOT", "LINK", "SUI"];
const KEYS: [&str; 20] =
    ["(", ")", "%", "C", "7", "8", "9", "/", "4", "5", "6", "*", "1", "2", "3", "-", "0", ".", "sqrt", "+"];
const EXAMPLES: [&str; 3] = ["sqrt(256)", "15% of 2400", "((145 * 12) / 4)"];

#[derive(Clone, Debug, PartialEq)]
pub enum PanelMsg {
    Tab(PanelTab),
    Close,
    CalcKey(&'static str),
    CalcExample(&'static str),
    CurrencyMode(bool),
    CurrencyRefresh,
    Swap,
    /// The converter's source and target.
    Pair(String, String),
    Topic(&'static str),
    NewsRefresh,
    City(String),
    FindCity,
    DefaultCity,
    WeatherRefresh,
    Screen(super::screen_tab::ScreenMsg),
}

/// The expression after a keypad press.
pub fn press_key(expression: &str, key: &str) -> String {
    match key {
        "C" => String::new(),
        "sqrt" => format!("sqrt({expression})"),
        key => format!("{expression}{key}"),
    }
}

fn is_uk() -> bool {
    language() == Language::Uk
}

/// The 37 DIP tinted square and two lines of a tab's heading.
pub(super) fn heading(ui: &mut Ui<'_, Msg>, area: Rect, (glyph, color): (char, u32), title: &str, sub: &str) {
    let p = Palette::of(ui.theme());
    let tile = Rect::new(area.x, area.y, 37.0, 37.0);
    ui.fill(tile, 12.0, hex(color).with_alpha(0.15));
    ui.stroke(tile, 12.0, 1.0, hex(color).with_alpha(0.3));
    style::glyph(ui, glyph, tile.center(), 20.0, hex(color));
    let w = (area.w - 45.0).max(0.0);
    style::label(ui, title, Rect::new(area.x + 45.0, area.y + 1.0, w, 19.0), text(13.5, 700), p.ink1);
    style::label(ui, sub, Rect::new(area.x + 45.0, area.y + 21.0, w, 16.0), text(11.0, 400), p.ink4);
}

/// A clickable area of the panel; the caller paints it.
pub(super) fn chip(ui: &mut Ui<'_, Msg>, key: &str, rect: Rect, name: &str, action: PanelMsg) -> Response {
    let r = style::hit(ui, key, rect, name, Msg::Panel(action));
    style::focus_ring(ui, &r, 10.0);
    r
}

impl ChatView {
    pub(super) fn paint_tab(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        data: &ChatData<'_>,
        tab: PanelTab,
        body: Rect,
        bounds: Rect,
        out: &mut Outcome,
    ) {
        let side = match tab {
            PanelTab::Map => {
                let focus = std::mem::take(&mut self.focus_field);
                let mut m = Default::default();
                ui.with_id("tab-map", |ui| {
                    m = crate::shell::widgets::map::view(
                        ui,
                        &mut self.map,
                        &self.tile_ids,
                        body,
                        focus,
                        Msg::Inside,
                    );
                });
                out.map_geocode = m.geocode;
                out.map_tiles = m.need_tiles;
                out.open_url = m.open_url;
                out.again |= m.changed;
                return;
            }
            PanelTab::Sudoku => {
                let focus = std::mem::take(&mut self.focus_field);
                let mut s = Default::default();
                ui.with_id("tab-sudoku", |ui| {
                    s = crate::shell::widgets::sudoku::view(
                        ui,
                        &mut self.sudoku,
                        body,
                        focus,
                        Msg::Inside,
                    );
                });
                out.sudoku_changed = s.changed;
                out.again |= s.changed;
                return;
            }
            PanelTab::Screen => {
                self.screen_body(ui, data, body, out);
                return;
            }
            PanelTab::Widget(side) => side,
        };
        let widget = data.widgets.get(side.id());
        if side == SideTab::News {
            self.news_tab(ui, widget, body, out);
            return;
        }
        let content_h = self.panel.content_h.max(body.h);
        let mut scroll = self.panel.scroll;
        let mut used = 0.0;
        let mut popup = None;
        ui.scroll_view("panel-scroll", body, &mut scroll, content_h, |ui| {
            let top = ui.remaining().y;
            let area = Rect::new(body.x + 16.0, top + 16.0, body.w - 32.0, body.h);
            let bottom = match side {
                SideTab::Calculator => self.calc_tab(ui, area, out),
                SideTab::Currency => self.currency_tab(ui, widget, area, &mut popup, out),
                SideTab::Weather => self.weather_tab(ui, widget, area, out),
                _ => self.card_tab(ui, data, side, area, out),
            };
            used = bottom - top + 16.0;
        });
        self.panel.scroll = scroll;
        // A list of codes opens above the scrolled content and outside its clip.
        if let Some(popup) = popup {
            self.code_popup(ui, popup, bounds, out);
        }
        if (used - self.panel.content_h).abs() > 0.5 {
            self.panel.content_h = used;
            out.again = true;
        }
    }

    /// Files (with its field), timer and stopwatch, and the plain cards.
    fn card_tab(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        data: &ChatData<'_>,
        side: SideTab,
        area: Rect,
        out: &mut Outcome,
    ) -> f32 {
        let p = Palette::of(ui.theme());
        let width = area.w.min(520.0);
        let x = area.x + (area.w - width) / 2.0;
        let mut y = area.y;
        if side == SideTab::Files {
            let field = Rect::new(x, y, width, 38.0);
            ui.fill(field, 12.0, p.tint(0.04));
            ui.stroke(field, 12.0, 1.0, p.tint(0.12));
            let r = ui.text_field_at(field, tr("File name"), &mut self.find, "");
            if self.find.text().is_empty() {
                let at = Rect::new(field.x + 10.0, field.y, field.w - 20.0, field.h);
                style::label(ui, tr("Type a file name and press Enter"), at, mono(12.0, 400), p.ink5);
            }
            if let Some(id) = r.response.id.filter(|_| std::mem::take(&mut self.focus_field)) {
                ui.request_focus(id);
            }
            if r.submitted {
                out.find = Some(self.find.text().to_owned());
            }
            y += 50.0;
            if self.find.text().trim().is_empty() {
                return y;
            }
        }
        let both: &[SideTab] = match side {
            SideTab::Timer => &[SideTab::Timer, SideTab::Stopwatch],
            _ => std::slice::from_ref(&side),
        };
        let now = (data.now / 1_000_000) as i64;
        for &item in both {
            let Some(widget) = data.widgets.get(item.id()) else { continue };
            let shown = widget.card(now);
            let at = Rect::new(x, y, width, 0.0);
            ui.with_id(item.id(), |ui| {
                card::paint(ui, widget, &shown, at, |cmd| Msg::Widget(item.id().into(), cmd));
            });
            y += card::height(widget, &shown) + 12.0;
        }
        y
    }

    fn calc_tab(&mut self, ui: &mut Ui<'_, Msg>, area: Rect, out: &mut Outcome) -> f32 {
        let p = Palette::of(ui.theme());
        let green = hex(0x34d399);
        let sub = tr("Instant expression calculation");
        heading(ui, area, ('\u{E8EF}', 0x34d399), tr("Calculator"), sub);
        let card = Rect::new(area.x, area.y + 51.0, area.w, 119.0);
        ui.fill(card, 16.0, p.tint(0.05));
        ui.stroke(card, 16.0, 1.0, p.tint(0.1));
        let field = Rect::new(card.x + 16.5, card.y + 16.5, card.w - 33.0, 37.0);
        ui.fill(field, 12.0, p.surface0.with_alpha(0.7));
        ui.stroke(field, 12.0, 1.0, hex(0x10b981).with_alpha(0.5));
        let r = ui.text_field_at(field, tr("Expression to calculate"), &mut self.calc, "");
        if self.calc.text().is_empty() {
            let at = Rect::new(field.x + 12.0, field.y, field.w - 24.0, field.h);
            style::label(ui, tr("Enter expression (e.g., 145 * 12 / 4)"), at, mono(13.0, 400), p.ink4);
        }
        if let Some(id) = r.response.id.filter(|_| std::mem::take(&mut self.focus_field)) {
            ui.request_focus(id);
        }
        if r.changed {
            out.calc = Some(self.calc.text().to_owned());
        }
        ui.fill(Rect::new(field.x, field.bottom() + 8.0, field.w, 1.0), 0.0, p.tint(0.05));
        let row = Rect::new(field.x, field.bottom() + 20.0, field.w, 32.0);
        style::label(ui, tr("Result:"), Rect::new(row.x, row.y + 2.0, 120.0, row.h), mono(11.5, 400), p.ink4);
        match echo_core::resolve::evaluate_calc(self.calc.text().trim()) {
            Some((_, result, _)) => {
                let copy = Rect::new(row.right() - 24.0, row.y + 4.0, 24.0, 24.0);
                let value = Rect::new(row.x + 130.0, row.y, (row.w - 160.0).max(0.0), row.h);
                style::right(ui, &result, value, mono(23.0, 700), green);
                style::icon(ui, "calc-copy", copy, '\u{E8C8}', 14.0, tr("Copy result"), Msg::Copy(result.clone()));
            }
            None => style::right(ui, "\u{2014}", row, mono(23.0, 700), green),
        }

        let top = card.bottom() + 14.0;
        let w = (area.w - 18.0) / 4.0;
        for (i, key) in KEYS.iter().enumerate() {
            let rect = Rect::new(area.x + (i % 4) as f32 * (w + 6.0), top + (i / 4) as f32 * 38.0, w, 32.0);
            let r = chip(ui, &format!("calc-{key}"), rect, key, PanelMsg::CalcKey(key));
            let (fill, ink) = match *key {
                "+" | "-" | "*" | "/" | "%" => (hex(0x10b981).with_alpha(0.2), hex(0x6ee7b7)),
                "C" => (hex(0xf43f5e).with_alpha(0.2), hex(0xfda4af)),
                _ => (p.tint(0.05), p.ink2),
            };
            ui.fill(rect, 12.0, fill);
            if r.hovered {
                ui.fill(rect, 12.0, p.tint(0.07));
            }
            style::centered(ui, key, rect, mono(11.5, 700), ink);
        }
        let mut y = top + 5.0 * 38.0 - 6.0 + 24.0;
        let title = tr("Example expressions").to_uppercase();
        style::label(ui, &title, Rect::new(area.x, y, area.w, 16.0), text(11.0, 600), p.ink4);
        y += 22.0;
        let mut x = area.x;
        for example in EXAMPLES {
            let w = style::width_of(ui, example, mono(11.5, 400)) + 20.0;
            let rect = Rect::new(x, y, w, 25.0);
            x += w + 6.0;
            let r = chip(ui, example, rect, example, PanelMsg::CalcExample(example));
            ui.fill(rect, 8.0, p.tint(if r.hovered { 0.1 } else { 0.05 }));
            ui.stroke(rect, 8.0, 1.0, p.tint(0.05));
            style::centered(ui, example, rect, mono(11.5, 400), p.ink3);
        }
        y + 25.0
    }

    fn currency_tab(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        widget: Option<&Widget>,
        area: Rect,
        popup: &mut Option<CodePopup>,
        out: &mut Outcome,
    ) -> f32 {
        let p = Palette::of(ui.theme());
        let amber = hex(0xfbbf24);
        let crypto = self.panel.crypto;
        let mode = usize::from(crypto);
        let (mut loading, mut error) = (false, String::new());
        if let Some(Widget::Currency { crypto: kind, state, .. }) = widget {
            match state {
                Load::Ready(rates) => self.panel.rates[usize::from(*kind)] = Some(rates.clone()),
                Load::Loading => loading = true,
                Load::Failed(e) => error.clone_from(e),
            }
        }
        let rates = self.panel.rates[mode].clone();
        let source = rates.as_ref().map(|r| r.note.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| {
            if crypto { tr("CoinGecko 24h rates") } else { tr("Currency exchange rates") }.to_owned()
        });
        let title = if crypto { tr("Cryptocurrencies") } else { tr("Currency Converter") };
        heading(ui, Rect::new(area.x, area.y, area.w - 180.0, 37.0), (COINS, 0xfbbf24), title, &source);

        let refresh = Rect::new(area.right() - 27.0, area.y + 5.0, 26.0, 26.0);
        let name = tr("Refresh rates");
        style::icon(ui, "rates-refresh", refresh, '\u{E72C}', 14.0, name, Msg::Panel(PanelMsg::CurrencyRefresh));
        let labels = [tr("Fiat"), tr("₿ Crypto")];
        let widths = labels.map(|l| style::width_of(ui, l, text(12.0, 600)) + 18.0);
        let total = widths[0] + widths[1] + 4.0;
        let group = Rect::new(refresh.x - 8.0 - total, area.y + 3.0, total, 31.0);
        ui.fill(group, 12.0, p.tint(0.02));
        ui.stroke(group, 12.0, 1.0, p.tint(0.1));
        let mut x = group.x + 2.0;
        for (i, label) in labels.iter().enumerate() {
            let rect = Rect::new(x, group.y + 2.0, widths[i], 27.0);
            x += widths[i];
            let active = (i == 1) == crypto;
            chip(ui, label, rect, label, PanelMsg::CurrencyMode(i == 1));
            if active {
                ui.fill(rect, 10.0, hex(0xf59e0b).with_alpha(0.2));
                ui.stroke(rect, 10.0, 1.0, hex(0xf59e0b).with_alpha(0.4));
            }
            style::centered(ui, label, rect, text(12.0, 600), if active { hex(0xfcd34d) } else { p.ink4 });
        }

        let card = Rect::new(area.x, area.y + 51.0, area.w, 192.0);
        ui.fill(card, 16.0, p.tint(0.05));
        ui.stroke(card, 16.0, 1.0, p.tint(0.1));
        let inner = card.w - 29.0;
        let cx = card.x + 14.5;
        let label = if crypto { tr("Crypto amount") } else { tr("Amount to convert") };
        style::label(ui, label, Rect::new(cx, card.y + 15.0, inner, 16.0), text(11.0, 600), p.ink4);
        let field = Rect::new(cx, card.y + 37.0, inner, 41.0);
        ui.fill(field, 12.0, p.tint(0.03));
        ui.stroke(field, 12.0, 1.0, p.tint(0.1));
        let amount = if crypto { &mut self.panel.crypto_amount } else { &mut self.panel.amount };
        ui.with_field_font(mono(16.0, 700), |ui| {
            if ui.text_field_at(field, label, amount, "").changed {
                out.again = true;
            }
        });
        let amount = panels::typed_amount(amount.text());

        let (from, to) = rates
            .as_ref()
            .map(|r| (r.from.clone(), r.to.clone()))
            .unwrap_or_else(|| self.panel.currency_pair[mode].clone());
        let half = ((inner - 49.0 - 16.0) / 2.0).max(40.0);
        let boxes = [Rect::new(cx, card.y + 90.0, half, 35.0), Rect::new(cx + half + 65.0, card.y + 90.0, half, 35.0)];
        let swap = Rect::new(cx + half + 8.0, card.y + 90.0, 49.0, 35.0);
        for (side, rect) in boxes.into_iter().enumerate() {
            let current = if side == 0 { &from } else { &to };
            let options = code_options(crypto, side, current);
            let selected = options.iter().position(|o| o == current).unwrap_or(0);
            ui.fill(rect, 12.0, p.tint(0.03));
            ui.stroke(rect, 12.0, 1.0, p.tint(0.1));
            let state = if side == 0 { &mut self.panel.from } else { &mut self.panel.to };
            let name = if side == 0 { "currency-from" } else { "currency-to" };
            let mut request = None;
            ui.with_field_font(mono(12.0, 700), |ui| {
                request = ui.select_at(rect, name, &options, selected, state).popup;
            });
            if let Some(request) = request {
                *popup = Some(CodePopup { side, anchor: rect, size: request.size, pair: (from.clone(), to.clone()) });
            }
        }
        chip(ui, "swap", swap, tr("Swap"), PanelMsg::Swap);
        ui.fill(swap, 12.0, p.tint(0.04));
        ui.stroke(swap, 12.0, 1.0, p.tint(0.1));
        style::glyph(ui, ARROW_RIGHT, swap.center(), 16.0, p.ink3);

        ui.fill(Rect::new(cx, card.y + 137.0, inner, 1.0), 0.0, p.tint(0.05));
        let line = Rect::new(cx, card.y + 146.0, inner, 32.0);
        let rate = rates.as_ref().and_then(|r| panels::unit_rate(&r.headline, r.amount));
        if let Some(rate) = rate.filter(|_| !loading && error.is_empty()) {
            let result = amount * rate;
            let shown = panels::grouped(result, panels::decimals_for(result), is_uk());
            let w = style::width_of(ui, &shown, mono(23.0, 700));
            style::label(ui, &shown, Rect::new(line.x, line.y, w, line.h), mono(23.0, 700), amber);
            let unit = Rect::new(line.x + w + 6.0, line.y + 4.0, 60.0, line.h - 4.0);
            style::label(ui, &to, unit, text(12.0, 700), hex(0xfde68a));
            let places = if rate >= 1.0 { 4 } else { 6 };
            let each = format!("1 {from} = {rate:.places$} {to}");
            let at = Rect::new(line.x, line.y + 4.0, line.w, line.h - 4.0);
            style::right(ui, &each, at, mono(11.0, 400), p.ink4);
        } else if loading {
            style::label(ui, tr("Loading…"), line, text(12.0, 400), p.ink4);
        } else {
            let danger = ui.theme().danger;
            style::label(ui, &error, line, text(12.0, 400), danger);
        }

        let mut y = card.bottom() + 12.0;
        let Some(rates) = rates.filter(|r| !r.items.is_empty()) else { return y };
        let title =
            if crypto { tr("CoinGecko Rates (24h)").to_owned() } else { format!("{} ({})", tr("Rates"), rates.note) };
        let head = Rect::new(area.x, y, area.w, 16.0);
        style::label(ui, &title.to_uppercase(), head, text(11.0, 600), p.ink4);
        style::right(ui, tr("Click to select"), head, mono(10.0, 400), p.ink5);
        y += 25.0;
        let w = (area.w - 8.0) / 2.0;
        let mut row_h: f32 = 0.0;
        for (i, item) in rates.items.iter().enumerate() {
            if i % 2 == 0 && i > 0 {
                y += row_h + 8.0;
                row_h = 0.0;
            }
            let cash = item.buy.zip(item.sell);
            let h = if cash.is_some() || item.change_24h.is_some() { 60.0 } else { 37.0 };
            row_h = row_h.max(h);
            let rect = Rect::new(area.x + (i % 2) as f32 * (w + 8.0), y, w, h);
            let selected = item.code.eq_ignore_ascii_case(&from);
            let pick = PanelMsg::Pair(item.code.clone(), to.clone());
            let r = chip(ui, &item.code, rect, &item.code, pick);
            let fill =
                if selected { hex(0xf59e0b).with_alpha(0.1) } else { p.tint(if r.hovered { 0.1 } else { 0.05 }) };
            ui.fill(rect, 12.0, fill);
            ui.stroke(rect, 12.0, 1.0, if selected { hex(0xf59e0b).with_alpha(0.5) } else { p.tint(0.05) });
            let line = Rect::new(rect.x + 10.0, rect.y + 9.0, rect.w - 20.0, 18.0);
            style::label(ui, &item.code, line, text(12.0, 700), p.ink1);
            let places = if item.rate >= 10.0 { 2 } else { 4 };
            let value = format!("{} {}", panels::grouped(item.rate, places, is_uk()), item.quote);
            style::right(ui, &value, line, mono(11.5, 600), hex(0xfcd34d));
            if h > 40.0 {
                ui.fill(Rect::new(line.x, rect.y + 31.0, line.w, 1.0), 0.0, p.tint(0.05));
            }
            let second = Rect::new(line.x, rect.y + 36.0, line.w, 16.0);
            if let Some((buy, sell)) = cash {
                style::label(ui, &format!("{} {buy:.2}", tr("Buy:")), second, text(10.0, 400), p.ink4);
                style::right(ui, &format!("{} {sell:.2}", tr("Sell:")), second, text(10.0, 400), p.ink4);
            } else if let Some(change) = item.change_24h {
                let color = if change >= 0.0 { ui.theme().ok } else { ui.theme().danger };
                style::right(ui, &format!("{change:+.2}%"), second, mono(10.0, 700), color);
            }
        }
        y + row_h
    }

    fn code_popup(&mut self, ui: &mut Ui<'_, Msg>, popup: CodePopup, bounds: Rect, out: &mut Outcome) {
        let CodePopup { side, anchor, size, pair } = popup;
        let current = if side == 0 { &pair.0 } else { &pair.1 };
        let options = code_options(self.panel.crypto, side, current);
        let selected = options.iter().position(|o| o == current).unwrap_or(0);
        let y = (anchor.bottom() + 4.0).min(bounds.h - size.y - 4.0).max(4.0);
        let at = Rect::new(anchor.x, y, size.x.min(anchor.w), size.y);
        let state = if side == 0 { &mut self.panel.from } else { &mut self.panel.to };
        if let Some(i) = ui.select_popup(at, &options, selected, state) {
            state.close();
            let chosen = options[i].clone();
            let (from, to) = if side == 0 { (chosen, pair.1) } else { (pair.0, chosen) };
            out.todo.push(PanelMsg::Pair(from, to));
        }
    }
}

/// An open list of currency codes.
struct CodePopup {
    /// 0 is the source, 1 the target.
    side: usize,
    anchor: Rect,
    size: Point,
    pair: (String, String),
}

fn code_options(crypto: bool, side: usize, current: &str) -> Vec<String> {
    let mut list: Vec<&str> = match (crypto, side) {
        (false, _) => FIAT.to_vec(),
        (true, 0) => [CRYPTO, FIAT].concat(),
        (true, _) => [FIAT, CRYPTO].concat(),
    };
    if !list.contains(&current) {
        list.insert(0, current);
    }
    list.into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keypad_edits_the_expression() {
        assert_eq!(press_key("12", "+"), "12+");
        assert_eq!(press_key("16", "sqrt"), "sqrt(16)");
        assert_eq!(press_key("12+3", "C"), "");
    }
}
