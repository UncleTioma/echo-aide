use echo_core::{
    i18n::tr,
    settings_form::{self as form, Id},
    shell_mode::ShellMode,
    textbox::TextBox,
};
use echo_ui::{Point, PopupRequest, Rect, Role, Spec, TextAlign, Ui};

use super::super::settings_look::{
    aligned, button, button_a11y, hex, icon, input_box, mono_of, put, ring, style, style_of, toggle_switch, wrap_lines,
    Look, Mark, Tone,
};
use super::fetch::{describe_state, State, Status};
use super::marks;
use super::{ServerState, SettingsPage};

pub(super) const ROW_PAD_Y: f32 = 14.0;
pub(super) const PAD_X: f32 = 16.0;

pub(in crate::shell) struct RowSpec {
    pub(in crate::shell) title: String,
    pub(in crate::shell) control_w: f32,
    pub(in crate::shell) control_h: f32,
    pub(in crate::shell) desc_small: bool,
    /// Controls took most of the card: the description goes under them, full width.
    pub(in crate::shell) stacked: bool,
    /// Id in `echo_core::feature_marks`, empty for rows without a "new" dot.
    pub(in crate::shell) feature: &'static str,
    pub(in crate::shell) lines: Vec<String>,
    pub(in crate::shell) height: f32,
}

impl RowSpec {
    pub(in crate::shell) fn measure<A: Clone>(
        ui: &mut Ui<'_, A>,
        card_w: f32,
        title: impl Into<String>,
        desc: impl Into<String>,
        control: Point,
        desc_small: bool,
    ) -> Self {
        let title = title.into();
        let desc = desc.into();
        let desc_st = style_of(if desc_small { 11.5 } else { 12.0 });
        let gap = if control.x > 0.0 { 16.0 } else { 0.0 };
        let label_w = (card_w - 2.0 * PAD_X - control.x - gap).max(80.0);
        let mut lines = wrap_lines(ui, &desc, label_w, &desc_st);
        let inner = card_w - 2.0 * PAD_X;
        // Only a narrow column that wraps badly; rows that look fine keep the side layout.
        let mut stacked = false;
        if control.x > 0.0 && lines.len() >= 3 && label_w < inner * 0.45 {
            let full = wrap_lines(ui, &desc, inner, &desc_st);
            if full.len() < lines.len() {
                lines = full;
                stacked = true;
            }
        }
        let desc_h = lines.len() as f32 * 16.0;
        let height = if stacked {
            control.y.max(18.0) + 6.0 + desc_h
        } else {
            (18.0 + if lines.is_empty() { 0.0 } else { 2.0 + desc_h }).max(control.y)
        } + 2.0 * ROW_PAD_Y;
        Self { title, control_w: control.x, control_h: control.y, desc_small, stacked, feature: "", lines, height }
    }

    pub(in crate::shell) fn feature(mut self, id: &'static str) -> Self {
        self.feature = id;
        self
    }

    pub(in crate::shell) fn draw_text<A: Clone>(&self, ui: &mut Ui<'_, A>, k: &Look, area: Rect) -> Rect {
        let gap = if self.control_w > 0.0 { 16.0 } else { 0.0 };
        let label_w = (area.w - 2.0 * PAD_X - self.control_w - gap).max(80.0);
        let desc_st = style_of(if self.desc_small { 11.5 } else { 12.0 });
        let desc_h = self.lines.len() as f32 * 16.0;
        // `cy`: middle of the title-and-control line.
        let (cy, title_y, mut y, desc_w) = if self.stacked {
            let row_h = self.control_h.max(18.0);
            let top = area.center().y - (row_h + 6.0 + desc_h) / 2.0;
            let cy = top + row_h / 2.0;
            (cy, cy - 9.0, top + row_h + 6.0, area.w - 2.0 * PAD_X)
        } else {
            let text_h = 18.0 + if self.lines.is_empty() { 0.0 } else { 2.0 + desc_h };
            let top = area.center().y - text_h / 2.0;
            (area.center().y, top, top + 20.0, label_w)
        };
        put(ui, &self.title, Rect::new(area.x + PAD_X, title_y, label_w, 18.0), style(13.0, 500), k.ink1);
        // Pointing at the row is enough to have seen it.
        if ui.input().pointer.is_some_and(|p| area.contains(p)) {
            marks::mark(&[self.feature]);
        } else if let Some(tone) = marks::tone(self.feature) {
            let end = ui.measure(&self.title, &style(13.0, 500)).x.ceil().min(label_w);
            marks::dot(ui, area.x + PAD_X + end + 10.0, title_y + 9.0, tone);
        }
        for line in &self.lines {
            put(ui, line, Rect::new(area.x + PAD_X, y, desc_w, 16.0), desc_st, k.ink4);
            y += 16.0;
        }
        Rect::new(area.right() - PAD_X - self.control_w, cy - self.control_h / 2.0, self.control_w, self.control_h)
    }
}

pub(in crate::shell) fn draw_group<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    band: Rect,
    y: &mut f32,
    title: Option<&str>,
    heights: &[f32],
    mut draw_item: impl FnMut(&mut Ui<'_, A>, usize, Rect),
) {
    if let Some(t) = title {
        put(ui, &t.to_uppercase(), Rect::new(band.x, *y, band.w, 16.0), style(11.0, 400), k.label);
        *y += 24.0;
    }
    let total_h: f32 = heights.iter().sum();
    let card = Rect::new(band.x, *y, band.w, total_h);
    ui.fill(card, 12.0, k.card);
    let mut cy = *y;
    for (i, &h) in heights.iter().enumerate() {
        if i > 0 {
            ui.fill(Rect::new(band.x, cy, band.w, 1.0), 0.0, k.card_line);
        }
        draw_item(ui, i, Rect::new(band.x, cy, band.w, h));
        cy += h;
    }
    ui.stroke(card, 12.0, 1.0, k.card_line);
    *y += total_h + 20.0;
}

pub(super) fn draw_segmented<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    right: f32,
    cy: f32,
    options: &[(String, String)],
    current: &str,
    noop: &A,
) -> Option<String> {
    let st = style_of(12.0);
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.measure(l, &st).x.ceil() + 26.0).collect();
    let total_w = widths.iter().sum::<f32>() + 4.0 * widths.len().saturating_sub(1) as f32;
    let mut x = right - total_w;
    let mut picked = None;
    for ((val, label), w) in options.iter().zip(widths) {
        let b = Rect::new(x, cy - 16.0, w, 32.0);
        x += w + 4.0;
        let id = ui.make_id(val);
        let mut spec = Spec::clickable(Role::Button, label, noop.clone());
        let selected = val == current;
        spec.selected = selected;
        let r = ui.widget(id, b, spec);
        if selected {
            ui.fill(b, 8.0, k.accent.with_alpha(0.15));
        } else if r.hovered && r.enabled {
            ui.fill(b, 8.0, k.tint(0.05));
        }
        ui.stroke(b, 8.0, 1.0, if selected { k.accent } else { k.line2 });
        aligned(ui, label, b, st, k.ink1, TextAlign::Center);
        ring(ui, &r, 8.0);
        if r.clicked {
            picked = Some(val.clone());
        }
    }
    picked
}

pub(super) fn segmented_width<A: Clone>(ui: &mut Ui<'_, A>, options: &[(String, String)]) -> f32 {
    let st = style_of(12.0);
    let widths: f32 = options.iter().map(|(_, l)| ui.measure(l, &st).x.ceil() + 26.0).sum();
    widths + 4.0 * options.len().saturating_sub(1) as f32
}

pub(super) fn select_width<A: Clone>(ui: &mut Ui<'_, A>, options: &[(String, String)], max_w: f32) -> f32 {
    // The text box of `Ui::select_at`: body font, a pad on each side and a square for the chevron.
    let t = ui.theme();
    let (st, chrome) = (t.font_body, 2.0 * t.pad_x + t.control_h);
    let longest = options.iter().map(|(_, l)| ui.measure(l, &st).x.ceil()).fold(0.0f32, f32::max);
    (longest + chrome + 2.0).clamp(150.0, max_w.max(150.0))
}

pub(super) fn draw_ai_helper_text<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    a11y: &str,
    rect: Rect,
    field: &mut TextBox,
    secret: bool,
    placeholder: &str,
) -> bool {
    input_box(ui, k, rect);
    let r = if secret {
        ui.secret_field_at(rect, a11y, field, placeholder)
    } else {
        ui.text_field_at(rect, a11y, field, placeholder)
    };
    r.submitted || !r.response.focused
}

pub(super) fn provider_server_tone(st: ServerState) -> (Tone, &'static str) {
    match st {
        ServerState::NotChecked => (Tone::Neutral, "Not checked"),
        ServerState::Checking => (Tone::Neutral, "Checking…"),
        ServerState::Online => (Tone::Ok, "Online"),
        ServerState::Unavailable => (Tone::Bad, "Unavailable"),
    }
}

pub(super) struct Advanced<'a> {
    pub band: Rect,
    pub idx: usize,
    pub summary: &'a str,
    pub heights: &'a [f32],
}

impl SettingsPage {
    pub(super) fn draw_advanced<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        y: &mut f32,
        adv: Advanced<'_>,
        noop: &A,
        mut draw_row: impl FnMut(&mut Self, &mut Ui<'_, A>, usize, Rect),
    ) {
        let band = adv.band;
        let open = self.adv_open[adv.idx];
        let head_h = 50.0;
        let body_h: f32 = if open { adv.heights.iter().sum() } else { 0.0 };
        let card = Rect::new(band.x, *y, band.w, head_h + body_h);
        ui.fill(card, 12.0, k.card);
        let head_r = Rect::new(band.x, *y, band.w, head_h);
        let id = ui.make_id(&("advanced", adv.idx));
        let mut spec = Spec::clickable(Role::Button, tr("Advanced"), noop.clone());
        spec.expanded = Some(open);
        let r = ui.widget(id, head_r, spec);
        icon(
            ui,
            if open { Mark::ChevronDown } else { Mark::ChevronRight },
            Point::new(band.x + 22.0, head_r.center().y),
            12.0,
            k.ink1,
        );
        put(
            ui,
            tr("Advanced"),
            Rect::new(band.x + 34.0, head_r.center().y - 9.0, 140.0, 18.0),
            style(13.0, 400),
            k.ink1,
        );
        aligned(
            ui,
            adv.summary,
            Rect::new(band.x + 170.0, head_r.center().y - 9.0, band.w - 186.0, 18.0),
            style_of(12.0),
            k.ink4,
            TextAlign::End,
        );
        ring(ui, &r, 12.0);
        if r.clicked {
            self.adv_open[adv.idx] = !open;
        }
        let mut cy = *y + head_h;
        if open {
            for (i, &h) in adv.heights.iter().enumerate() {
                ui.fill(Rect::new(band.x, cy, band.w, 1.0), 0.0, k.card_line);
                draw_row(self, ui, i, Rect::new(band.x, cy, band.w, h));
                cy += h;
            }
        }
        ui.stroke(card, 12.0, 1.0, k.card_line);
        *y += head_h + body_h + 20.0;
    }

    pub(super) fn draw_text_input<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, id: Id, a11y: &str, rect: Rect) {
        let value = form::value(id, &self.settings);
        input_box(ui, k, rect);
        let field = self.texts.entry(id).or_insert_with(|| {
            let mut t = TextBox::new();
            t.insert(&value);
            t
        });
        let r = ui.text_field_at(rect, a11y, field, "");
        if r.submitted || !r.response.focused && field.text().trim() != value {
            self.commit_text(id);
        }
    }

    pub(super) fn draw_select<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        id: Id,
        name: &str,
        rect: Rect,
        options: &[(String, String)],
    ) -> Option<(Id, PopupRequest)> {
        let labels: Vec<&str> = options.iter().map(|c| c.1.as_str()).collect();
        let current = form::value(id, &self.settings);
        let selected = options.iter().position(|c| c.0 == current).unwrap_or(0);
        ui.push_id(&id);
        input_box(ui, k, rect);
        let state = self.selects.entry(id).or_default();
        let response = ui.select_at(rect, name, &labels, selected, state);
        ui.pop_id();
        response.popup.map(|p| (id, p))
    }

    pub(super) fn draw_general<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        popups: &mut Vec<(Id, PopupRequest)>,
        noop: &A,
    ) {
        let w = band.w;
        let name = RowSpec::measure(
            ui,
            w,
            tr("Your name"),
            tr("Leave empty to use your Windows account name."),
            Point::new(180.0, 32.0),
            false,
        );
        let player_label = echo_core::hub::player_choice_name(&self.settings.hub_player);
        let player_w = (ui.measure(&player_label, &style_of(12.5)).x.ceil() + 68.0).clamp(200.0, (w * 0.45).max(200.0));
        let r_player = RowSpec::measure(
            ui,
            w,
            tr("Player"),
            tr("Music player opened from the bar and the Hub's \"Now playing\" card."),
            Point::new(player_w, 32.0),
            false,
        );
        draw_group(ui, k, band, y, Some(tr("Hub")), &[name.height, r_player.height], |ui, i, area| {
            if i == 0 {
                let c = name.draw_text(ui, k, area);
                self.draw_text_input(ui, k, Id::HubName, tr("Your name"), c);
            } else {
                let c = r_player.draw_text(ui, k, area);
                self.draw_hub_player_control(ui, k, c, &player_label, noop);
            }
        });
        let follow = self.settings.follow_windows_theme;
        let r_theme = RowSpec::measure(
            ui,
            w,
            tr("Echo theme"),
            tr("Applies to the Echo window and Echo Bar."),
            Point::new(0.0, 0.0),
            false,
        )
        .feature("settings:general.theme");
        let r_follow = RowSpec::measure(
            ui,
            w,
            tr("Follow Windows theme"),
            tr("Automatically switches between Dark and Light to match your Windows theme. Choosing a theme below turns this off."),
            Point::new(34.0, 20.0),
            true,
        ).feature("settings:general.follow_windows_theme");
        draw_group(ui, k, band, y, Some(tr("Appearance")), &[r_theme.height, r_follow.height, 148.0], |ui, i, area| {
            match i {
                0 => {
                    r_theme.draw_text(ui, k, area);
                }
                1 => {
                    let c = r_follow.draw_text(ui, k, area);
                    if toggle_switch(ui, k, c, tr("Follow Windows theme"), follow, noop) {
                        self.change(|s| s.follow_windows_theme = !follow);
                    }
                }
                _ => self.draw_theme_cards(ui, k, area, noop),
            }
        });

        let lang_opts = form::choices(Id::Language, &self.settings, &self.context);
        let news_opts = form::choices(Id::NewsLanguage, &self.settings, &self.context);
        let lang_w = segmented_width(ui, &lang_opts);
        let news_w = segmented_width(ui, &news_opts);
        let r_lang = RowSpec::measure(
            ui,
            w,
            tr("Interface language"),
            tr("Changes app UI, voice prompts, and command responses."),
            Point::new(lang_w, 32.0),
            false,
        )
        .feature("settings:general.language");
        let r_news = RowSpec::measure(
            ui,
            w,
            tr("News sources"),
            tr("Choose English or Ukrainian news feeds, or match the interface language."),
            Point::new(news_w, 32.0),
            false,
        )
        .feature("settings:general.news_language");
        draw_group(ui, k, band, y, Some(tr("Language")), &[r_lang.height, r_news.height], |ui, i, area| {
            let (id, spec, opts) =
                if i == 0 { (Id::Language, &r_lang, &lang_opts) } else { (Id::NewsLanguage, &r_news, &news_opts) };
            let c = spec.draw_text(ui, k, area);
            ui.push_id(&id);
            let cur = form::value(id, &self.settings);
            if let Some(val) = draw_segmented(ui, k, c.right(), c.center().y, opts, &cur, noop) {
                self.change(|s| form::set_value(id, s, &val));
            }
            ui.pop_id();
        });

        let bar_opts = form::choices(Id::BarMode, &self.settings, &self.context);
        let bar_w = segmented_width(ui, &bar_opts);
        let r_bar =
            RowSpec::measure(ui, w, tr("Bar behaviour"), tr(form::BAR_MODE_HINT), Point::new(bar_w, 32.0), false)
                .feature("settings:general.bar_mode");
        let has_bar = ShellMode::parse(&self.settings.shell_mode).surfaces().bar;
        let mut mode_rows = vec![176.0];
        if has_bar {
            mode_rows.push(r_bar.height);
        }
        draw_group(ui, k, band, y, Some(tr("Mode")), &mode_rows, |ui, i, area| {
            if i == 0 {
                self.draw_mode_cards(ui, k, area, noop);
                return;
            }
            let c = r_bar.draw_text(ui, k, area);
            ui.push_id(&Id::BarMode);
            let cur = form::value(Id::BarMode, &self.settings);
            if let Some(val) = draw_segmented(ui, k, c.right(), c.center().y, &bar_opts, &cur, noop) {
                self.change(|s| form::set_value(Id::BarMode, s, &val));
            }
            ui.pop_id();
        });

        let r_vol = RowSpec::measure(
            ui,
            w,
            tr("Show volume in the pill (hide the Windows flyout)"),
            "",
            Point::new(34.0, 20.0),
            true,
        )
        .feature("settings:general.pill_volume");
        draw_group(ui, k, band, y, Some(tr("Echo Bar")), &[r_vol.height], |ui, _, area| {
            let c = r_vol.draw_text(ui, k, area);
            let on = self.settings.pill_volume;
            if toggle_switch(ui, k, c, tr("Show volume in the pill (hide the Windows flyout)"), on, noop) {
                self.change(|s| s.pill_volume = !on);
            }
        });

        let r_vh = RowSpec::measure(
            ui,
            w,
            tr("Talk to Echo"),
            tr("Hold or press to start listening"),
            Point::new(240.0, 32.0),
            false,
        );
        let r_th =
            RowSpec::measure(ui, w, tr("Type to Echo"), tr("Open text input window"), Point::new(240.0, 32.0), false);
        let vh_err = self.hotkey_errors.get(&Id::VoiceHotkey).cloned();
        let th_err = self.hotkey_errors.get(&Id::TextHotkey).cloned();
        let vh_h = r_vh.height + if vh_err.is_some() { 18.0 } else { 0.0 };
        let th_h = r_th.height + if th_err.is_some() { 18.0 } else { 0.0 };
        draw_group(ui, k, band, y, Some(tr("Hotkeys")), &[vh_h, th_h], |ui, i, area| {
            let (id, spec, err) = if i == 0 {
                (Id::VoiceHotkey, &r_vh, vh_err.as_deref())
            } else {
                (Id::TextHotkey, &r_th, th_err.as_deref())
            };
            self.draw_hotkey_row(ui, k, id, (spec, err), area, noop);
        });

        self.draw_clipboard(ui, k, band, y, noop);

        let cp_opts = form::choices(Id::CurrencyProvider, &self.settings, &self.context);
        let cp_w = select_width(ui, &cp_opts, w * 0.45);
        let r_cp = RowSpec::measure(
            ui,
            w,
            tr("Currency provider"),
            tr("Rate source for the currency converter and bar widget."),
            Point::new(cp_w, 32.0),
            false,
        )
        .feature("settings:general.currency_provider");
        let r_fiat = RowSpec::measure(
            ui,
            w,
            tr("Currency pair"),
            tr("Base and quote ISO codes for the bar widget (e.g. USD / UAH, EUR / USD)."),
            Point::new(242.0, 32.0),
            false,
        )
        .feature("settings:general.currency_pair");
        let r_crypto = RowSpec::measure(
            ui,
            w,
            tr("Crypto pair"),
            tr("Coin and quote currency for the crypto bar widget (CoinGecko)."),
            Point::new(242.0, 32.0),
            false,
        )
        .feature("settings:general.crypto_pair");
        draw_group(
            ui,
            k,
            band,
            y,
            Some(tr("Currency & Crypto")),
            &[r_cp.height, r_fiat.height, r_crypto.height],
            |ui, i, area| match i {
                0 => {
                    let c = r_cp.draw_text(ui, k, area);
                    if let Some(p) = self.draw_select(ui, k, Id::CurrencyProvider, tr("Currency provider"), c, &cp_opts)
                    {
                        popups.push(p);
                    }
                }
                1 => {
                    let c = r_fiat.draw_text(ui, k, area);
                    self.draw_pair_selects(
                        ui,
                        k,
                        c,
                        (Id::CurrencyBase, tr("Base currency")),
                        (Id::CurrencyQuote, tr("Quote currency")),
                        popups,
                    );
                }
                _ => {
                    let c = r_crypto.draw_text(ui, k, area);
                    self.draw_pair_selects(
                        ui,
                        k,
                        c,
                        (Id::CryptoCoin, tr("Cryptocurrency")),
                        (Id::CryptoQuote, tr("Crypto quote currency")),
                        popups,
                    );
                }
            },
        );

        let r_auto = RowSpec::measure(
            ui,
            w,
            tr("Launch with Windows"),
            tr("Echo starts in the background after you sign in"),
            Point::new(34.0, 20.0),
            true,
        );
        draw_group(ui, k, band, y, Some(tr("Startup")), &[r_auto.height], |ui, _, area| {
            let c = r_auto.draw_text(ui, k, area);
            if toggle_switch(ui, k, c, tr("Launch with Windows"), self.autostart_on, noop) {
                let on = self.autostart_on;
                match self.autostart.set(!on) {
                    Ok(()) => {
                        self.autostart_on = !on;
                        self.saved = true;
                        self.notice.clear();
                    }
                    Err(e) => self.notice = format!("{}: {e}", tr("Could not save")),
                }
            }
        });
    }

    fn draw_theme_cards<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, area: Rect, noop: &A) {
        const THEMES: [(&str, &str, u32, u32, u32, u32); 3] = [
            ("dark", "Dark", 0x121214, 0x171717, 0x262626, 0x818cf8),
            ("light", "Light", 0xf6f6f4, 0xffffff, 0xd8d8d2, 0x4f46e5),
            ("midnight", "Midnight", 0x0b1220, 0x101c2e, 0x223752, 0x38bdf8),
        ];
        let w = (area.w - 24.0 - 16.0) / 3.0;
        let current = super::super::services::theme_id(&self.settings);
        let current = if current.is_empty() { "dark" } else { current };
        let mut picked = None;
        for (i, (id, name, window, panel, line, accent)) in THEMES.into_iter().enumerate() {
            let card = Rect::new(area.x + 12.0 + i as f32 * (w + 8.0), area.y + 12.0, w, area.h - 24.0);
            let selected = current == id;
            let wid = ui.make_id(id);
            let mut spec = Spec::clickable(Role::Button, tr(name), noop.clone());
            spec.selected = selected;
            let r = ui.widget(wid, card, spec);
            if selected {
                ui.fill(card, 12.0, k.accent.with_alpha(0.12));
            }
            ui.stroke(card, 12.0, 1.0, if selected { k.accent } else { k.line2 });
            let shot = Rect::new(card.x + 12.0, card.y + 12.0, w - 24.0, 72.0);
            ui.fill(shot, 8.0, hex(window));
            ui.stroke(shot, 8.0, 1.0, hex(line));
            let inner = Rect::new(shot.x + 12.0, shot.y + 8.0, shot.w - 24.0, 40.0);
            ui.stroke(inner, 4.0, 1.0, hex(line));
            let side = Rect::new(inner.x + 4.0, inner.y + 4.0, inner.w / 3.0, 32.0);
            ui.fill(side, 4.0, hex(panel));
            ui.fill(Rect::new(inner.right() - 16.0, inner.y + 8.0, 8.0, 8.0), 4.0, hex(accent));
            let bar = Rect::new(shot.x + 8.0, shot.bottom() - 16.0, shot.w - 16.0, 8.0);
            ui.fill(bar, 4.0, hex(panel));
            ui.stroke(bar, 4.0, 1.0, hex(line));
            put(ui, tr(name), Rect::new(card.x + 12.0, shot.bottom() + 12.0, w - 24.0, 20.0), style(13.0, 500), k.ink1);
            ring(ui, &r, 12.0);
            if r.clicked {
                picked = Some(id);
            }
        }
        if let Some(id) = picked {
            self.change(|s| form::set_value(Id::Theme, s, id));
        }
    }

    fn draw_mode_cards<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, area: Rect, noop: &A) {
        let w = (area.w - 24.0 - 16.0) / 3.0;
        let current = ShellMode::parse(&self.settings.shell_mode).as_str();
        let mut picked = None;
        for (i, (id, title, desc)) in form::SHELL_MODES.into_iter().enumerate() {
            let card = Rect::new(area.x + 12.0 + i as f32 * (w + 8.0), area.y + 12.0, w, area.h - 24.0);
            let selected = current == id;
            let wid = ui.make_id(id);
            let mut spec = Spec::clickable(Role::Button, tr(title), noop.clone());
            spec.selected = selected;
            let r = ui.widget(wid, card, spec);
            if selected {
                ui.fill(card, 12.0, k.accent.with_alpha(0.12));
            }
            ui.stroke(card, 12.0, 1.0, if selected { k.accent } else { k.line2 });
            let shot = Rect::new(card.x + 12.0, card.y + 12.0, w - 24.0, 72.0);
            ui.fill(shot, 8.0, k.input);
            ui.stroke(shot, 8.0, 1.0, k.line2);
            let top_box = Rect::new(shot.x + 12.0, shot.y + 12.0, shot.w - 24.0, 28.0);
            if id != "bar" {
                ui.fill(top_box, 4.0, k.accent.with_alpha(0.15));
                ui.stroke(top_box, 4.0, 1.0, k.accent);
            } else {
                ui.stroke(top_box, 4.0, 1.0, k.line);
            }
            let bot_bar = Rect::new(shot.x + 8.0, shot.bottom() - 20.0, shot.w - 16.0, 12.0);
            if id == "assistant" {
                ui.stroke(bot_bar, 0.0, 1.0, k.line2);
            } else {
                ui.fill(bot_bar, 6.0, k.accent.with_alpha(0.15));
                ui.stroke(bot_bar, 6.0, 1.0, k.accent);
            }
            put(
                ui,
                tr(title),
                Rect::new(card.x + 12.0, shot.bottom() + 12.0, w - 24.0, 18.0),
                style(13.0, 500),
                k.ink1,
            );
            let d_lines = wrap_lines(ui, tr(desc), w - 24.0, &style_of(12.0));
            for (li, line) in d_lines.iter().take(2).enumerate() {
                put(
                    ui,
                    line,
                    Rect::new(card.x + 12.0, shot.bottom() + 32.0 + li as f32 * 15.0, w - 24.0, 15.0),
                    style_of(12.0),
                    k.ink4,
                );
            }
            ring(ui, &r, 12.0);
            if r.clicked && !selected {
                picked = Some(id);
            }
        }
        if let Some(id) = picked {
            self.change(|s| form::set_value(Id::ShellMode, s, id));
        }
    }

    pub(super) fn draw_hotkey_row<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        id: Id,
        row: (&RowSpec, Option<&str>),
        area: Rect,
        noop: &A,
    ) {
        let (spec, err) = row;
        let mut text_area = area;
        if err.is_some() {
            text_area.h -= 18.0;
        }
        let _ = spec.draw_text(ui, k, text_area);
        let right = area.right() - PAD_X;
        let cy = text_area.center().y;
        let waiting = self.capturing == Some(id);
        ui.push_id(&id);
        if waiting {
            let cancel_txt = tr("Cancel");
            let cw = (ui.measure(cancel_txt, &style(12.0, 500)).x.ceil() + 24.0).max(70.0);
            let cancel_r = Rect::new(right - cw, cy - 15.0, cw, 30.0);
            let prompt_txt = tr("Press new shortcut…");
            let pw = ui.measure(prompt_txt, &style_of(12.0)).x.ceil() + 24.0;
            let prompt_r = Rect::new(cancel_r.x - 8.0 - pw, cy - 15.0, pw, 30.0);
            ui.fill(prompt_r, 8.0, k.accent.with_alpha(0.1));
            ui.stroke(prompt_r, 8.0, 1.0, k.accent);
            aligned(ui, prompt_txt, prompt_r, style_of(12.0), k.indigo_soft, TextAlign::Center);
            if button(ui, k, cancel_r, cancel_txt, noop) {
                self.capturing = None;
                self.hotkey_errors.remove(&id);
            }
        } else {
            let btn_txt = tr("Change");
            let bw = (ui.measure(btn_txt, &style(12.0, 500)).x.ceil() + 24.0).max(72.0);
            let btn_r = Rect::new(right - bw, cy - 15.0, bw, 30.0);
            if button_a11y(ui, k, btn_r, btn_txt, &spec.title, noop) {
                self.hotkey_errors.remove(&id);
                self.capturing = Some(id);
            }
            let val = form::value(id, &self.settings);
            let parts: Vec<&str> = val.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
            let mono = mono_of(11.5);
            let plus_w = ui.measure("+", &style_of(12.0)).x.ceil() + 6.0;
            let cap_ws: Vec<f32> = parts.iter().map(|p| ui.measure(p, &mono).x.ceil() + 14.0).collect();
            let total_w: f32 = cap_ws.iter().sum::<f32>() + plus_w * parts.len().saturating_sub(1) as f32;
            let mut kx = btn_r.x - 10.0 - total_w;
            for (idx, (part, cw)) in parts.iter().zip(cap_ws).enumerate() {
                if idx > 0 {
                    aligned(ui, "+", Rect::new(kx, cy - 10.0, plus_w, 20.0), style_of(12.0), k.ink5, TextAlign::Center);
                    kx += plus_w;
                }
                let cap = Rect::new(kx, cy - 12.0, cw, 24.0);
                ui.fill(cap, 6.0, k.input);
                ui.stroke(cap, 6.0, 1.0, k.line_key);
                ui.fill(Rect::new(cap.x + 2.0, cap.bottom() - 1.5, cap.w - 4.0, 1.5), 1.0, k.line_key);
                aligned(ui, part, cap, mono, k.ink2, TextAlign::Center);
                kx += cw;
            }
        }
        if let Some(msg) = err {
            aligned(
                ui,
                msg,
                Rect::new(area.x + PAD_X, area.bottom() - 22.0, area.w - 2.0 * PAD_X, 16.0),
                style_of(11.5),
                k.danger,
                TextAlign::End,
            );
        }
        ui.pop_id();
    }

    fn draw_pair_selects<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        rect: Rect,
        left: (Id, &str),
        right: (Id, &str),
        popups: &mut Vec<(Id, PopupRequest)>,
    ) {
        let box_w = 112.0;
        let r1 = Rect::new(rect.x, rect.y, box_w, 32.0);
        let slash = Rect::new(r1.right(), rect.y, 18.0, 32.0);
        let r2 = Rect::new(slash.right(), rect.y, box_w, 32.0);
        let opts1 = form::choices(left.0, &self.settings, &self.context);
        let opts2 = form::choices(right.0, &self.settings, &self.context);
        if let Some(p) = self.draw_code_select(ui, k, left.0, left.1, r1, &opts1) {
            popups.push(p);
        }
        aligned(ui, "/", slash, style_of(13.0), k.ink4, TextAlign::Center);
        if let Some(p) = self.draw_code_select(ui, k, right.0, right.1, r2, &opts2) {
            popups.push(p);
        }
    }

    fn draw_code_select<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        id: Id,
        name: &str,
        rect: Rect,
        options: &[(String, String)],
    ) -> Option<(Id, PopupRequest)> {
        let current = form::value(id, &self.settings);
        let selected = options.iter().position(|c| c.0 == current).unwrap_or(0);
        ui.push_id(&id);
        let wid = ui.make_id(name);
        let state = self.selects.entry(id).or_default();
        let opens = ui.events().iter().any(|e| match e {
            echo_ui::Event::Click { id: c, .. } => *c == wid,
            echo_ui::Event::Key { id: kk, key } => *kk == Some(wid) && key.key == echo_ui::Key::Down,
            _ => false,
        });
        if opens && !ui.is_disabled() {
            if state.open {
                state.close();
            } else {
                state.open_at(selected);
            }
        }
        let mut spec: Spec<A> = Spec::focusable(Role::ComboBox, name);
        spec.value = Some(current.clone());
        spec.expanded = Some(state.open);
        spec.cursor = echo_ui::Cursor::Hand;
        let r = ui.widget(wid, rect, spec);
        input_box(ui, k, rect);
        let text_r = Rect::new(rect.x + 10.0, rect.y, (rect.w - 34.0).max(20.0), rect.h);
        aligned(ui, &current, text_r, mono_of(12.0), k.ink1, TextAlign::Start);
        icon(ui, Mark::ChevronDown, Point::new(rect.right() - 14.0, rect.center().y), 12.0, k.ink4);
        ring(ui, &r, 8.0);
        let popup = state.open.then(|| PopupRequest {
            id: wid,
            kind: echo_ui::PopupKind::Select,
            anchor: rect,
            size: Point::new(240.0, 290.0),
        });
        ui.pop_id();
        popup.map(|p| (id, p))
    }

    fn draw_hub_player_control<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, rect: Rect, label: &str, noop: &A) {
        ui.push_id(&Id::HubPlayer);
        let wid = ui.make_id("hub-player");
        let mut spec = Spec::clickable(Role::ComboBox, tr("Player"), noop.clone());
        spec.value = Some(label.to_string());
        spec.expanded = Some(self.player_picker.open);
        let r = ui.widget(wid, rect, spec);
        input_box(ui, k, rect);
        if r.hovered && r.enabled {
            ui.stroke(rect, 8.0, 1.0, k.line2);
        }
        let icon_r = Rect::new(rect.x + 10.0, rect.y + (rect.h - 16.0) / 2.0, 16.0, 16.0);
        match (&self.settings.hub_player, self.player_icon) {
            (echo_core::hub::PlayerChoice::App(_), Some(id)) => ui.image(id, icon_r),
            (echo_core::hub::PlayerChoice::Echo, _) => {
                super::super::lucide::draw(ui, super::super::lucide::Icon::RadioTower, icon_r, 14.0, hex(0xec4899));
            }
            (echo_core::hub::PlayerChoice::Nothing, _) => {
                super::super::lucide::draw(ui, super::super::lucide::Icon::Ban, icon_r, 14.0, k.ink4);
            }
            _ => {
                super::super::lucide::draw(ui, super::super::lucide::Icon::Music, icon_r, 14.0, k.ink4);
            }
        }
        let text_r =
            Rect::new(icon_r.right() + 8.0, rect.y, (rect.right() - 26.0 - icon_r.right() - 8.0).max(20.0), rect.h);
        aligned(ui, label, text_r, style_of(12.5), k.ink1, TextAlign::Start);
        icon(ui, Mark::ChevronDown, Point::new(rect.right() - 14.0, rect.center().y), 12.0, k.ink4);
        ring(ui, &r, 8.0);
        ui.pop_id();
        if r.clicked {
            self.open_player_picker();
        }
    }
}

pub(super) fn download_action_label(state: Option<&State>) -> &'static str {
    match state {
        Some(s) if s.status.is_active() => tr("Cancel"),
        Some(s) if matches!(s.status, Status::Failed(_)) => tr("Retry"),
        _ => tr("Download"),
    }
}

pub(super) fn download_extra_height<A: Clone>(ui: &mut Ui<'_, A>, card_w: f32, state: Option<&State>) -> f32 {
    let Some(st) = state else { return 0.0 };
    if st.status.is_active() {
        return 36.0;
    }
    if matches!(st.status, Status::Failed(_) | Status::Cancelled) {
        let info = describe_state(st);
        let lines = wrap_lines(ui, &info.detail, (card_w - 2.0 * PAD_X).max(80.0), &style_of(11.5));
        return lines.len().max(1) as f32 * 15.0 + 10.0;
    }
    0.0
}

pub(super) fn draw_download_footer<A: Clone>(ui: &mut Ui<'_, A>, k: &Look, area: Rect, state: &State) {
    let info = describe_state(state);
    let x = area.x + PAD_X;
    let w = (area.w - 2.0 * PAD_X).max(40.0);
    if state.status.is_active() {
        let top = area.bottom() - 36.0;
        let detail_w = ui.measure(&info.detail, &style_of(11.5)).x.ceil();
        let title_w = (w - detail_w - 12.0).max(40.0);
        put(ui, &info.title, Rect::new(x, top, title_w, 16.0), style_of(11.5), k.ink2);
        aligned(ui, &info.detail, Rect::new(x, top, w, 16.0), style_of(11.5), k.ink4, TextAlign::End);
        let bar = Rect::new(x, top + 20.0, w, 6.0);
        ui.region(bar, echo_ui::Dir::Column, 0.0, echo_ui::CrossAlign::Start, |ui| {
            ui.progress_bar(&info.title, info.ratio);
        });
    } else if matches!(state.status, Status::Failed(_) | Status::Cancelled) {
        let color = if matches!(state.status, Status::Failed(_)) { k.danger } else { k.ink4 };
        let lines = wrap_lines(ui, &info.detail, w, &style_of(11.5));
        let start_y = area.bottom() - (lines.len().max(1) as f32 * 15.0 + 10.0);
        for (idx, line) in lines.iter().enumerate() {
            put(ui, line, Rect::new(x, start_y + idx as f32 * 15.0, w, 15.0), style_of(11.5), color);
        }
    }
}
