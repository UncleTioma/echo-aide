//! Rates ticket choices, using the converter's lists and searchable keyboard control.
use super::*;

impl ChatView {
    pub(in crate::shell::chat) fn paint_rates_choice(&mut self, ui: &mut Ui<'_, Msg>, bounds: Rect) {
        let area = Rect::new(bounds.x + 20.0, bounds.y + 24.0, (bounds.w - 40.0).min(340.0), 222.0);
        ui.fill(area, 12.0, ui.theme().surface);
        let labels = [tr("Main pair"), tr("Extra pair 1"), tr("Extra pair 2"), tr("Base currency")];
        let mut values =
            self.hub.rates_choice.selection(&self.panel.currency_pair[0].0, &self.panel.currency_pair[0].1);
        values.resize(3, String::new());
        values.push(if self.hub.rates_choice.base.is_empty() {
            self.panel.currency_pair[0].1.clone()
        } else {
            self.hub.rates_choice.base.clone()
        });
        let mut popup = None;
        for i in 0..4 {
            let at = Rect::new(area.x + 130.0, area.y + 12.0 + i as f32 * 49.0, area.w - 142.0, 34.0);
            style::label(ui, labels[i], Rect::new(area.x + 12.0, at.y, 115.0, 34.0), text(12.0, 500), ui.theme().text);
            let mut options = super::super::tabs::code_options(i != 3, 0, &values[i]);
            if i == 1 || i == 2 {
                options.retain(|v| !v.is_empty());
                options.insert(0, tr("None").into());
            }
            let selected = options.iter().position(|s| s == &values[i]).unwrap_or(0);
            let was_open = self.hub.rate_select[i].open;
            let response = ui.select_at(at, labels[i], &options, selected, &mut self.hub.rate_select[i]);
            if let Some(request) = response.popup {
                if !was_open {
                    for (j, state) in self.hub.rate_select.iter_mut().enumerate() {
                        if j != i {
                            state.close();
                        }
                    }
                }
                popup = Some((i, options, selected, at, request.size));
            }
        }
        if let Some((i, options, selected, anchor, size)) = popup {
            let at = Rect::new(
                anchor.x,
                anchor.bottom() + 4.0,
                size.x.min(anchor.w),
                size.y.min((bounds.bottom() - anchor.bottom() - 8.0).max(40.0)),
            );
            if let Some(index) = ui.select_popup(at, &options, selected, &mut self.hub.rate_select[i]) {
                self.hub.rate_select[i].close();
                values[i] = if options[index] == tr("None") { String::new() } else { options[index].clone() };
                let base = values.pop().unwrap_or_default();
                values.retain(|v| !v.is_empty());
                let choice = hub::RatesChoice { symbols: values, base };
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
        for name in ["Main pair", "Extra pair 1", "Extra pair 2", "Base currency"] {
            assert!(session.frame().hits.iter().any(|h| h.name == tr(name) && h.focusable));
        }
        let main = session.frame().a11y_nodes.iter().find(|n| n.name == tr("Main pair")).unwrap().id;
        session.interaction.set_focus(Some(main));
        step(&mut view, &mut session, Input::default().with_key(KeyPress::plain(Key::Enter)));
        assert!(view.hub.rate_select[0].open);
        step(&mut view, &mut session, Input::default().with_text("BTC"));
        step(&mut view, &mut session, Input::default().with_key(KeyPress::plain(Key::Enter)));
        let choice = view.hub.pending_rates.as_ref().unwrap();
        assert_eq!(choice.symbols[0], "BTC");
        assert_eq!(choice.base, "UAH");
        assert!(!view.hub.rate_select[0].open);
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
}
