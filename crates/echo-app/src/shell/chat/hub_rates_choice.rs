//! Rates ticket choices, using the converter's lists and searchable keyboard control.
use super::*;
use echo_core::i18n::tr_in;

impl ChatView {
    pub(in crate::shell::chat) fn paint_rates_choice(&mut self, ui: &mut Ui<'_, Msg>, bounds: Rect) {
        let pad = 12.0;
        let area = Rect::new(bounds.x + 20.0, bounds.y + 24.0, (bounds.w - 40.0).min(340.0), 204.0);
        ui.block(area, "rates-choice");
        ui.fill(area, 12.0, ui.theme().surface);
        ui.stroke(area, 12.0, 1.0, ui.theme().line);
        let labels = ["Main pair", "Extra pair 1", "Extra pair 2"];
        let pairs = self.hub.rates_choice.selection(&self.panel.currency_pair[0].0, &self.panel.currency_pair[0].1);
        let mut slots: [Option<(String, String)>; 3] = [
            pairs
                .first()
                .cloned()
                .or_else(|| Some((self.panel.currency_pair[0].0.clone(), self.panel.currency_pair[0].1.clone()))),
            pairs.get(1).cloned(),
            pairs.get(2).cloned(),
        ];
        let inner_w = (area.w - 2.0 * pad).max(100.0);
        let arrow_w = 20.0;
        let select_w = ((inner_w - arrow_w) / 2.0).max(40.0);
        let control_h = 32.0;
        let none_label = tr_in("rates", "None");
        let mut popup = None;
        for i in 0..3 {
            let row_y = area.y + pad + i as f32 * 64.0;
            let row_title = tr(labels[i]);
            style::label(
                ui,
                row_title,
                Rect::new(area.x + pad, row_y, inner_w, 16.0),
                text(12.0, 500),
                ui.theme().text,
            );
            let ctrl_y = row_y + 20.0;
            let from_rect = Rect::new(area.x + pad, ctrl_y, select_w, control_h);
            let arrow_rect = Rect::new(from_rect.right(), ctrl_y, arrow_w, control_h);
            let to_rect = Rect::new(arrow_rect.right(), ctrl_y, select_w, control_h);
            style::centered(ui, "\u{2192}", arrow_rect, text(12.0, 500), ui.theme().text_dim);

            let from_val = slots[i].as_ref().map_or("", |(f, _)| f.as_str());
            let mut from_opts = super::super::tabs::code_options(true, 0, from_val);
            from_opts.retain(|v| !v.is_empty());
            if i > 0 {
                from_opts.insert(0, none_label.into());
            }
            let from_selected = from_opts.iter().position(|s| s == from_val).unwrap_or(0);
            let from_name = format!("{row_title}: {}", tr("From"));
            let from_idx = i * 2;
            let was_open = self.hub.rate_select[from_idx].open;
            let response =
                ui.select_at(from_rect, &from_name, &from_opts, from_selected, &mut self.hub.rate_select[from_idx]);
            if let Some(request) = response.popup {
                if !was_open {
                    for (j, state) in self.hub.rate_select.iter_mut().enumerate() {
                        if j != from_idx {
                            state.close();
                        }
                    }
                }
                popup = Some((from_idx, i, 0, from_opts, from_selected, from_rect, request.size));
            }

            let enabled = slots[i].is_some();
            let to_val = slots[i].as_ref().map_or("", |(_, t)| t.as_str());
            let to_opts =
                if enabled { super::super::tabs::code_options(true, 1, to_val) } else { vec![none_label.into()] };
            let to_selected = if enabled { to_opts.iter().position(|s| s == to_val).unwrap_or(0) } else { 0 };
            let to_name = format!("{row_title}: {}", tr("To"));
            let to_idx = i * 2 + 1;
            let was_open = self.hub.rate_select[to_idx].open;
            let mut to_popup = None;
            ui.disabled(!enabled, |ui| {
                to_popup =
                    ui.select_at(to_rect, &to_name, &to_opts, to_selected, &mut self.hub.rate_select[to_idx]).popup;
            });
            if let Some(request) = to_popup {
                if !was_open {
                    for (j, state) in self.hub.rate_select.iter_mut().enumerate() {
                        if j != to_idx {
                            state.close();
                        }
                    }
                }
                popup = Some((to_idx, i, 1, to_opts, to_selected, to_rect, request.size));
            }
        }
        if let Some((idx, row, side, options, selected, anchor, size)) = popup {
            let popup_w = size.x.min((bounds.w - 16.0).max(anchor.w));
            let popup_x = anchor.x.min((bounds.right() - popup_w - 8.0).max(bounds.x + 8.0));
            let below_h = bounds.bottom() - anchor.bottom() - 8.0;
            let above_h = anchor.y - bounds.y - 8.0;
            let (popup_y, popup_h) = if below_h >= size.y || below_h >= above_h {
                (anchor.bottom() + 4.0, size.y.min(below_h.max(40.0)))
            } else {
                let h = size.y.min(above_h.max(40.0));
                (anchor.y - 4.0 - h, h)
            };
            let at = Rect::new(popup_x, popup_y, popup_w, popup_h);
            if let Some(index) = ui.select_popup(at, &options, selected, &mut self.hub.rate_select[idx]) {
                self.hub.rate_select[idx].close();
                if side == 0 {
                    if row > 0 && options[index] == none_label {
                        slots[row] = None;
                    } else {
                        let chosen_from = options[index].clone();
                        let to = slots[row].as_ref().map(|(_, t)| t.clone()).unwrap_or_else(|| {
                            let fallback = slots[0]
                                .as_ref()
                                .map(|(_, t)| t.clone())
                                .unwrap_or_else(|| self.panel.currency_pair[0].1.clone());
                            if chosen_from == fallback {
                                if fallback == "USD" {
                                    "EUR".into()
                                } else {
                                    "USD".into()
                                }
                            } else {
                                fallback
                            }
                        });
                        slots[row] = Some((chosen_from, to));
                    }
                } else if let Some((_, t)) = &mut slots[row] {
                    *t = options[index].clone();
                }
                let choice = hub::RatesChoice { pairs: slots.into_iter().flatten().collect() };
                self.hub.rates_choice = choice.clone();
                self.hub.pending_rates = Some(choice);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Input, Key, KeyPress, RecordingCanvas, Session, Theme};
    #[test]
    fn rates_choice_is_named_searchable_and_keyboard_operable() {
        let mut view = ChatView::default();
        let mut session = Session::<Msg>::new();
        let step = |view: &mut ChatView, session: &mut Session<Msg>, input: Input| {
            session.run(
                &mut RecordingCanvas::new(),
                &Theme::dark(),
                1.0,
                &input,
                Rect::new(0.0, 0.0, 480.0, 600.0),
                |ui| view.paint_rates_choice(ui, Rect::new(0.0, 0.0, 480.0, 600.0)),
            );
        };
        step(&mut view, &mut session, Input::default());
        assert!(!session.frame().hits.iter().any(|h| h.name == tr("Base currency")));
        for label in ["Main pair", "Extra pair 1", "Extra pair 2"] {
            for side in ["From", "To"] {
                let name = format!("{}: {}", tr(label), tr(side));
                assert!(session.frame().hits.iter().any(|h| h.name == name && h.focusable), "missing {name}");
            }
        }
        let pick_by_keyboard = |view: &mut ChatView, session: &mut Session<Msg>, name: &str, query: &str| {
            let id = session.frame().a11y_nodes.iter().find(|n| n.name == name).unwrap().id;
            session.interaction.set_focus(Some(id));
            step(view, session, Input::default().with_key(KeyPress::plain(Key::Enter)));
            step(view, session, Input::default().with_text(query));
            step(view, session, Input::default().with_key(KeyPress::plain(Key::Enter)));
        };
        pick_by_keyboard(&mut view, &mut session, &format!("{}: {}", tr("Main pair"), tr("From")), "ETH");
        pick_by_keyboard(&mut view, &mut session, &format!("{}: {}", tr("Main pair"), tr("To")), "USD");
        pick_by_keyboard(&mut view, &mut session, &format!("{}: {}", tr("Extra pair 1"), tr("From")), "USD");
        pick_by_keyboard(&mut view, &mut session, &format!("{}: {}", tr("Extra pair 1"), tr("To")), "UAH");
        pick_by_keyboard(&mut view, &mut session, &format!("{}: {}", tr("Extra pair 2"), tr("From")), "UAH");
        pick_by_keyboard(&mut view, &mut session, &format!("{}: {}", tr("Extra pair 2"), tr("To")), "PLN");
        let choice = view.hub.pending_rates.as_ref().unwrap();
        assert_eq!(
            choice.pairs,
            [("ETH".into(), "USD".into()), ("USD".into(), "UAH".into()), ("UAH".into(), "PLN".into())]
        );
        assert!(view.hub.rate_select.iter().all(|s| !s.open));

        pick_by_keyboard(
            &mut view,
            &mut session,
            &format!("{}: {}", tr("Extra pair 2"), tr("From")),
            tr_in("rates", "None"),
        );
        assert_eq!(
            view.hub.pending_rates.as_ref().unwrap().pairs,
            [("ETH".into(), "USD".into()), ("USD".into(), "UAH".into())]
        );
        step(&mut view, &mut session, Input::default());
        let extra2_to =
            session.frame().hits.iter().find(|h| h.name == format!("{}: {}", tr("Extra pair 2"), tr("To"))).unwrap();
        assert!(!extra2_to.enabled);
    }

    #[test]
    fn rates_choice_fits_narrow_width_and_keeps_popup_inside_bounds() {
        for width in [320.0, 480.0] {
            let bounds = Rect::new(0.0, 0.0, width, 400.0);
            let mut view = ChatView::default();
            let mut session = Session::<Msg>::new();
            session.run(&mut RecordingCanvas::new(), &Theme::dark(), 1.0, &Input::default(), bounds, |ui| {
                view.paint_rates_choice(ui, bounds)
            });
            let panel = session.frame().hits.iter().find(|h| h.name == "rates-choice").unwrap().rect;
            assert!(panel.x >= bounds.x && panel.right() <= bounds.right());
            for label in ["Main pair", "Extra pair 1", "Extra pair 2"] {
                for side in ["From", "To"] {
                    let name = format!("{}: {}", tr(label), tr(side));
                    let hit = session.frame().hits.iter().find(|h| h.name == name).unwrap();
                    assert!(hit.rect.x >= panel.x + 11.9 && hit.rect.right() <= panel.right() - 11.9);
                    assert!(hit.rect.bottom() <= panel.bottom());
                }
            }
            let right_select = session
                .frame()
                .a11y_nodes
                .iter()
                .find(|n| n.name == format!("{}: {}", tr("Extra pair 2"), tr("To")))
                .unwrap()
                .id;
            session.interaction.set_focus(Some(right_select));
            session.run(
                &mut RecordingCanvas::new(),
                &Theme::dark(),
                1.0,
                &Input::default().with_key(KeyPress::plain(Key::Enter)),
                bounds,
                |ui| view.paint_rates_choice(ui, bounds),
            );
            let list = session.frame().hits.iter().find(|h| h.role == echo_ui::Role::List).unwrap().rect;
            assert!(list.x >= bounds.x && list.right() <= bounds.right());
            assert!(list.y >= bounds.y && list.bottom() <= bounds.bottom());
        }
    }

    #[test]
    fn a_long_crypto_quote_fits_the_ticket() {
        use echo_ui::{Canvas, DrawOp};
        let mut view = ChatView::default();
        view.hub.cards = vec![hub::Card { id: "rates".into(), ..Default::default() }];
        let big = "123,456,789.12";
        view.hub.external.insert(
            "rates",
            Content { big: big.into(), note: "BTC \u{2192} UAH \u{b7} CoinGecko".into(), rows: Vec::new() },
        );
        let live = HashMap::new();
        let data = ChatData {
            messages: Vec::new(),
            headers: &[],
            current: "fixture",
            revision: 0,
            streaming: false,
            can_continue: false,
            provider: "",
            model: String::new(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &live,
        };
        let mut canvas = RecordingCanvas::new();
        Session::<Msg>::new().run(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            Rect::new(0.0, 0.0, 480.0, 600.0),
            |ui| view.paint_home(ui, &data, Rect::new(0.0, 0.0, 480.0, 600.0)),
        );
        let (rect, font) = canvas
            .ops
            .iter()
            .find_map(|op| {
                if let DrawOp::Text { text, rect, style, .. } = op {
                    (text == big).then_some((*rect, *style))
                } else {
                    None
                }
            })
            .unwrap();
        assert!(canvas.measure_text(big, &font).x <= rect.w + 0.01);
    }

    struct NonlinearCanvas(RecordingCanvas);

    impl echo_ui::Canvas for NonlinearCanvas {
        fn fill_rrect(&mut self, rect: Rect, radius: f32, color: echo_ui::Color) {
            self.0.fill_rrect(rect, radius, color);
        }
        fn stroke_rrect(&mut self, rect: Rect, radius: f32, width: f32, color: echo_ui::Color) {
            self.0.stroke_rrect(rect, radius, width, color);
        }
        fn text(
            &mut self,
            text: &str,
            rect: Rect,
            style: &echo_ui::TextStyle,
            color: echo_ui::Color,
            opts: echo_ui::TextOpts,
        ) {
            self.0.text(text, rect, style, color, opts);
        }
        fn serif_text(&mut self, text: &str, rect: Rect, size: f32, weight: u16, color: echo_ui::Color) {
            self.0.serif_text(text, rect, size, weight, color);
        }
        fn measure_serif(&mut self, text: &str, width: f32, size: f32, weight: u16) -> Point {
            self.0.measure_serif(text, width, size, weight)
        }
        fn glyph(&mut self, glyph: char, rect: Rect, size: f32, color: echo_ui::Color) {
            self.0.glyph(glyph, rect, size, color);
        }
        fn image(&mut self, id: echo_ui::ImageId, rect: Rect) {
            self.0.image(id, rect);
        }
        fn line(&mut self, a: Point, b: Point, width: f32, color: echo_ui::Color) {
            self.0.line(a, b, width, color);
        }
        fn arc(
            &mut self,
            center: Point,
            radius: f32,
            start_deg: f32,
            sweep_deg: f32,
            width: f32,
            color: echo_ui::Color,
        ) {
            self.0.arc(center, radius, start_deg, sweep_deg, width, color);
        }
        fn path(&mut self, d: &'static str, rect: Rect, color: echo_ui::Color) {
            self.0.path(d, rect, color);
        }
        fn push_clip(&mut self, rect: Rect, radius: f32) {
            self.0.push_clip(rect, radius);
        }
        fn pop_clip(&mut self) {
            self.0.pop_clip();
        }
        fn push_opacity(&mut self, opacity: f32) {
            self.0.push_opacity(opacity);
        }
        fn pop_opacity(&mut self) {
            self.0.pop_opacity();
        }
        fn shadow(&mut self, rect: Rect, radius: f32, shadow: &echo_ui::Shadow) {
            self.0.shadow(rect, radius, shadow);
        }
        fn blur_behind(&mut self, rect: Rect, sigma: f32) {
            self.0.blur_behind(rect, sigma);
        }
        fn measure_text(&mut self, text: &str, style: &echo_ui::TextStyle) -> Point {
            Point::new(text.chars().count() as f32 * (style.size * 0.55).ceil(), (style.size * 1.25).ceil())
        }
        fn math_text(&mut self, text: &str, origin: Point, size: f32, y_scale: f32, color: echo_ui::Color) {
            self.0.math_text(text, origin, size, y_scale, color);
        }
        fn measure_math(&mut self, text: &str, size: f32) -> echo_ui::MathMetrics {
            self.0.measure_math(text, size)
        }
    }

    #[test]
    fn nonlinear_measurement_still_fits_big_rate_source_and_stub_rows() {
        use echo_core::widgets::{Load, RateRow, Rates, Widget};
        use echo_ui::{Canvas, DrawOp};
        let rates = Rates {
            headline: String::new(),
            note: "CoinGecko \u{b7} ExchangeRate API".into(),
            date: String::new(),
            amount: 1.0,
            from: "BTC".into(),
            to: "USD".into(),
            rows: vec![
                ("BTC \u{2192} USD".into(), echo_core::hub::format_rate(49_078.4)),
                ("EUR \u{2192} UAH".into(), echo_core::hub::format_rate(1.09)),
                ("USDT \u{2192} PLN".into(), echo_core::hub::format_rate(123_456_789.12)),
            ],
            items: vec![
                RateRow { code: "BTC".into(), rate: 49_078.4, quote: "USD".into(), ..Default::default() },
                RateRow { code: "EUR".into(), rate: 1.09, quote: "UAH".into(), ..Default::default() },
                RateRow { code: "USDT".into(), rate: 123_456_789.12, quote: "PLN".into(), ..Default::default() },
            ],
        };
        let mut live = HashMap::new();
        live.insert(
            "hub:rates".into(),
            Widget::Currency { crypto: false, query: (1.0, "BTC".into(), "USD".into()), state: Load::Ready(rates) },
        );
        let data = ChatData {
            messages: Vec::new(),
            headers: &[],
            current: "fixture",
            revision: 0,
            streaming: false,
            can_continue: false,
            provider: "",
            model: String::new(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &live,
        };
        for width in [582.0, 980.0] {
            let mut view = ChatView::default();
            view.hub.cards = vec![hub::Card { id: "rates".into(), ..Default::default() }];
            let mut canvas = NonlinearCanvas(RecordingCanvas::new());
            Session::<Msg>::new().run(
                &mut canvas,
                &Theme::dark(),
                1.0,
                &Input::default(),
                Rect::new(0.0, 0.0, width, 600.0),
                |ui| view.paint_home(ui, &data, Rect::new(0.0, 0.0, width, 600.0)),
            );
            let card = view.hub.hits.values().find(|(id, _)| id == "rates").unwrap().1;
            let perf_x = card.x + card.w * 0.56;
            let ops = std::mem::take(&mut canvas.0.ops);
            let find_text = |wanted: &str| {
                ops.iter()
                    .find_map(|op| match op {
                        DrawOp::Text { text, rect, style, .. } if text == wanted => Some((*rect, *style)),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing text {wanted:?} at width {width}"))
            };
            let (big_rect, big_style) = find_text("49\u{a0}078");
            assert!(canvas.measure_text("49\u{a0}078", &big_style).x <= big_rect.w - 1.9);
            assert!(big_rect.right() <= perf_x - 9.9);
            let (note_rect, note_style) = find_text("CoinGecko \u{b7} ExchangeRate API");
            assert!(canvas.measure_text("CoinGecko \u{b7} ExchangeRate API", &note_style).x <= note_rect.w - 1.9);
            assert!(note_rect.right() <= perf_x - 9.9);
            for (code, rate) in [("EUR \u{2192} UAH", "1.09"), ("USDT \u{2192} PLN", "123\u{a0}456\u{a0}789")] {
                let (code_rect, code_style) = find_text(code);
                let (rate_rect, rate_style) = find_text(rate);
                assert_eq!(code_rect.y, rate_rect.y);
                assert_eq!(code_rect.h, rate_rect.h);
                assert!(code_rect.x >= perf_x + 9.9);
                assert!(code_rect.right() <= rate_rect.x + 0.01);
                assert!(rate_rect.right() <= card.right() - 13.9);
                assert!(canvas.measure_text(code, &code_style).x <= code_rect.w - 1.9);
                assert!(canvas.measure_text(rate, &rate_style).x <= rate_rect.w - 1.9);
            }
        }
    }
}
