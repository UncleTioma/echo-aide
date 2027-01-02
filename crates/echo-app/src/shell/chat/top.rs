//! The command bar, the suggestions under it and the popups that open from its buttons.

use super::icons;
use super::provider;
use super::style::{self, hex, mono, text, Palette};
use super::view::{Areas, ChatData, ChatView, Msg};
use crate::shell::alias_form_view::{popover, AliasesPanel};
use crate::shell::feature_marks as marks;
use echo_core::{
    chat::{
        attach::{attachment_kind, format_size, is_image_attachment, AttachmentKind, QUICK_ACTIONS},
        FileAttachment,
    },
    i18n::tr,
    spotlight::{Intent, Row},
};
use echo_ui::{Color, EditorOpts, EditorResponse, ImageId, Point, Rect, Role, Shadow, Spec, TextStyle, ThemeKind, Ui};

/// Height of one suggestion row and of the list's header.
const BEST_H: f32 = 43.0;
/// Side of a suggestion's icon.
pub(super) const ROW_ICON: f32 = 20.0;
const HEADER: f32 = 29.0;

/// The buttons right of the model chip, left to right.
const BUTTONS: usize = 7;
const STEP: f32 = 38.0;
/// The lightning button's place in the bar.
const QUICK_BUTTON: usize = 4;

fn button_rect(bar: Rect, i: usize) -> Rect {
    if bar.w < 436.0 {
        let step = ((bar.w - 24.0) / BUTTONS as f32).min(STEP);
        return Rect::new(bar.x + 12.0 + i as f32 * step, bar.bottom() - 44.0, step.min(32.0), 32.0);
    }
    let x = bar.right() - 16.0 - 32.0 - (BUTTONS - 1 - i) as f32 * STEP;
    Rect::new(x, bar.bottom() - 44.0, 32.0, 32.0)
}

fn model_name<'a>(data: &'a ChatData<'_>) -> &'a str {
    if data.model.is_empty() {
        provider::label(data.provider)
    } else {
        &data.model
    }
}

pub(super) struct AttachmentBarLayout {
    pub chips: Vec<Rect>,
    pub chips_h: f32,
    pub actions: Vec<Rect>,
    pub actions_label: Rect,
    pub actions_h: f32,
}

pub(super) fn attachment_bar_layout(
    bar_x: f32,
    bar_y: f32,
    bar_w: f32,
    attachments: &[FileAttachment],
    measure: &mut dyn FnMut(&str, TextStyle) -> f32,
) -> AttachmentBarLayout {
    if attachments.is_empty() {
        return AttachmentBarLayout {
            chips: Vec::new(),
            chips_h: 0.0,
            actions: Vec::new(),
            actions_label: Rect::default(),
            actions_h: 0.0,
        };
    }
    let pad_x = 12.0;
    let pad_y = 6.0;
    let chip_h = 26.0;
    let gap = 6.0;
    let max_w = (bar_w - 2.0 * pad_x).max(80.0);
    let mut x = bar_x + pad_x;
    let mut y = bar_y + pad_y;
    let mut chips = Vec::with_capacity(attachments.len());
    for file in attachments {
        let name_w = measure(&file.name, text(12.0, 500)).min(140.0);
        let size = format_size(file.size);
        let size_w = if size.is_empty() { 0.0 } else { 6.0 + measure(&size, mono(10.0, 400)) };
        let chip_w = (60.0 + name_w + size_w).min(max_w);
        if x > bar_x + pad_x && x + chip_w > bar_x + bar_w - pad_x {
            x = bar_x + pad_x;
            y += chip_h + gap;
        }
        chips.push(Rect::new(x, y, chip_w, chip_h));
        x += chip_w + gap;
    }
    let chips_h = (y + chip_h + pad_y) - bar_y;

    let qy = bar_y + chips_h;
    let btn_h = 24.0;
    let qgap = 8.0;
    let qlabel = format!("{}:", tr("Quick actions"));
    let label_w = measure(&qlabel, text(11.0, 500));
    let mut qx = bar_x + pad_x;
    let mut qrow_y = qy + pad_y;
    let actions_label = Rect::new(qx, qrow_y, label_w, btn_h);
    qx += label_w + qgap;
    let mut actions = Vec::with_capacity(QUICK_ACTIONS.len());
    for act in QUICK_ACTIONS {
        let label = tr(act.label_key);
        let btn_w = (40.0 + measure(label, text(11.0, 500))).min(max_w);
        if qx > bar_x + pad_x && qx + btn_w > bar_x + bar_w - pad_x {
            qx = bar_x + pad_x;
            qrow_y += btn_h + gap;
        }
        actions.push(Rect::new(qx, qrow_y, btn_w, btn_h));
        qx += btn_w + qgap;
    }
    let actions_h = (qrow_y + btn_h + pad_y) - qy;
    AttachmentBarLayout { chips, chips_h, actions, actions_label, actions_h }
}

impl ChatView {
    pub(super) fn paint_bar(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, areas: &Areas) -> EditorResponse {
        let p = if self.hub.visible { super::hub::window_palette(ui) } else { Palette::of(ui.theme()) };
        let bar = areas.bar;
        // The ring of the focused field, then the field.
        let ring = Rect::new(bar.x - 2.0, bar.y - 2.0, bar.w + 4.0, bar.h + 4.0);
        // A drawer covers the whole bar; its ring would show around the drawer.
        let covered = self.side.is_some() && !self.panel.companion;
        if !covered {
            ui.stroke(ring, 18.0, 2.0, hex(0x3b82f6).with_alpha(0.2));
        }
        ui.fill(bar, 16.0, p.surface1);
        if !covered {
            ui.stroke(bar, 16.0, 1.0, hex(0x3b82f6).with_alpha(0.8));
        }

        let header =
            attachment_bar_layout(bar.x, bar.y, bar.w, data.attachments, &mut |s, st| style::width_of(ui, s, st));
        if !data.attachments.is_empty() {
            let dark = ui.theme().kind == ThemeKind::Dark;
            let chips_strip = Rect::new(bar.x, bar.y, bar.w, header.chips_h);
            let quick_strip = Rect::new(bar.x, bar.y + header.chips_h, bar.w, header.actions_h);
            ui.clip(bar, 16.0, |ui| {
                ui.fill(chips_strip, 0.0, if dark { p.over(0x18181b, 0.7) } else { p.tint(0.03) });
                ui.fill(Rect::new(bar.x, chips_strip.bottom() - 1.0, bar.w, 1.0), 0.0, p.tint(0.07));
                ui.fill(quick_strip, 0.0, if dark { p.over(0x18181b, 0.5) } else { p.tint(0.015) });
                ui.fill(Rect::new(bar.x, quick_strip.bottom() - 1.0, bar.w, 1.0), 0.0, p.tint(0.07));
            });
            let t = ui.theme().clone();
            let chip_bg = if dark { p.over(0x27272a, 1.0) } else { t.widget_bg };
            for (i, (file, chip)) in data.attachments.iter().zip(&header.chips).enumerate() {
                ui.fill(*chip, 8.0, chip_bg);
                ui.stroke(*chip, 8.0, 1.0, p.tint(0.1));
                let icon_box = Rect::new(chip.x + 8.0, chip.y + 4.0, 18.0, 18.0);
                if is_image_attachment(&file.name, &file.mime_type) {
                    if let Some(id) = self.thumbnails.get(&file.path) {
                        ui.clip(icon_box, 4.0, |ui| ui.image(*id, icon_box));
                        ui.stroke(icon_box, 4.0, 1.0, p.tint(0.15));
                    } else {
                        style::glyph(ui, icons::IMAGE_ICON, icon_box.center(), 14.0, hex(0x22d3ee));
                    }
                } else {
                    let (glyph, color) = match attachment_kind(&file.name, &file.mime_type) {
                        AttachmentKind::Spreadsheet => (icons::TABLE, t.ok),
                        AttachmentKind::Presentation => (icons::PRESENTATION, t.warn),
                        AttachmentKind::Pdf => (icons::FILE_TEXT, hex(0xf87171)),
                        AttachmentKind::Docx => (icons::FILE_TEXT, t.info),
                        AttachmentKind::Image => (icons::IMAGE_ICON, hex(0x22d3ee)),
                        AttachmentKind::Other => (icons::FILE_CODE, t.accent),
                    };
                    style::glyph(ui, glyph, icon_box.center(), 14.0, color);
                }
                let size_str = format_size(file.size);
                let size_w = if size_str.is_empty() { 0.0 } else { style::width_of(ui, &size_str, mono(10.0, 400)) };
                let close = Rect::new(chip.right() - 24.0, chip.y + 4.0, 18.0, 18.0);
                let text_start = icon_box.right() + 6.0;
                let text_end = (close.x - 4.0).max(text_start);
                let name_w = (text_end - text_start - if size_w > 0.0 { size_w + 6.0 } else { 0.0 }).max(0.0);
                let name_rect = Rect::new(text_start, chip.y, name_w, chip.h);
                style::label(ui, &file.name, name_rect, text(12.0, 500), p.ink2);
                if size_w > 0.0 {
                    let size_rect = Rect::new(name_rect.right() + 6.0, chip.y, size_w, chip.h);
                    style::label(ui, &size_str, size_rect, mono(10.0, 400), p.ink4);
                }
                ui.with_id(&i, |ui| {
                    let label = tr("Remove attachment");
                    let id = ui.make_id("remove");
                    let mut spec = Spec::clickable(Role::Button, label, Msg::RemoveAttachment(i));
                    spec.tooltip = Some(label.to_owned());
                    let r = ui.widget(id, close, spec);
                    if r.hovered {
                        ui.fill(close, 9.0, p.tint(0.1));
                    }
                    style::glyph(ui, '\u{E8BB}', close.center(), 10.0, if r.hovered { hex(0xf87171) } else { p.ink4 });
                    style::focus_ring(ui, &r, 9.0);
                });
            }
            let qlabel = format!("{}:", tr("Quick actions"));
            style::label(ui, &qlabel, header.actions_label, text(11.0, 500), p.ink4);
            for (act, rect) in QUICK_ACTIONS.iter().zip(&header.actions) {
                let label = tr(act.label_key);
                let prompt = tr(act.prompt_key).to_owned();
                let r = ui.with_id(act.id, |ui| {
                    let id = ui.make_id("quick-action");
                    ui.widget(id, *rect, Spec::clickable(Role::Button, label, Msg::Prompt(prompt)))
                });
                let bg = if r.hovered {
                    p.tint(0.12)
                } else if dark {
                    p.over(0x27272a, 0.8)
                } else {
                    t.widget_bg
                };
                ui.fill(*rect, 6.0, bg);
                ui.stroke(*rect, 6.0, 1.0, p.tint(if r.hovered { 0.15 } else { 0.06 }));
                let (glyph, color) = match act.id {
                    "summary" => (icons::FILE_TEXT, hex(0x38bdf8)),
                    "formulas" => ('\u{E8EF}', t.ok),
                    _ => (icons::TARGET, t.warn),
                };
                style::glyph(ui, glyph, Point::new(rect.x + 17.0, rect.center().y), 13.0, color);
                let text_rect = Rect::new(rect.x + 28.0, rect.y, (rect.w - 34.0).max(0.0), rect.h);
                style::label(ui, label, text_rect, text(11.0, 500), if r.hovered { p.ink1 } else { p.ink2 });
                style::focus_ring(ui, &r, 6.0);
            }
        }

        let middle = if bar.w < 436.0 { areas.editor.center().y } else { bar.bottom() - 28.0 };
        style::glyph(ui, '\u{E721}', Point::new(bar.x + 26.0, middle), 20.0, p.ink4);
        let asking = self.recordings_page.as_ref().is_some_and(|p| p.ask_target().is_some());
        let placeholder = tr(if asking {
            "Ask about this conversation…"
        } else {
            self.placeholder.current_key(!data.attachments.is_empty())
        });
        let response = ui.editor_with(
            areas.editor,
            "chat-input",
            &mut self.editor,
            EditorOpts { placeholder, submit_on_enter: true },
        );
        // The settings, drawers, history and quick aliases keep the keyboard for themselves.
        let owns_keys = self.settings.is_some()
            || self.side.is_some()
            || self.history_open
            || self.rename.is_some()
            || self.quick.is_some()
            || self.recordings_page.as_ref().is_some_and(|p| p.owns_keys());
        if let Some(id) = response.response.id.filter(|_| !owns_keys) {
            ui.request_focus(id);
        }

        // Old `ModelPill`: nothing to name, or no room for it, and nothing is drawn or clicked.
        // An open menu still hangs from the chip's place, here of zero width.
        let w = areas.chip_w;
        let chip = Rect::new(button_rect(bar, 0).x - 12.0 - w, middle - 11.0, w, 22.0);
        self.chip = chip;
        if w > 0.0 {
            let name = model_name(data);
            let r = style::hit(ui, "model-pill", chip, name, Msg::ToggleModels);
            ui.fill(chip, 11.0, p.tint(if r.hovered { 0.1 } else { 0.05 }));
            ui.stroke(chip, 11.0, 1.0, p.tint(0.1));
            let inner = Rect::new(chip.x + 8.0, chip.y, chip.w - 16.0, chip.h);
            style::centered(ui, name, inner, mono(11.0, 400), p.ink4);
            style::focus_ring(ui, &r, 11.0);
        }

        let send = if data.streaming { Msg::Stop } else { Msg::Capture };
        let buttons: [(&str, char, &str, Msg); BUTTONS] = [
            ("new-chat", '\u{E710}', tr("New chat (Ctrl+N)"), Msg::NewChat),
            ("history", '\u{E81C}', tr("Chat history"), Msg::ToggleHistory),
            if data.streaming {
                ("stop", '\u{E71A}', tr("Stop"), send)
            } else {
                ("screen", '\u{E722}', tr("Take a screenshot and attach to prompt"), send)
            },
            ("attach", '\u{E723}', tr("Attach files"), Msg::Attach),
            ("quick", '\u{E945}', tr("Aliases"), Msg::ToggleQuick),
            ("mic", '\u{E720}', tr("Voice mode (Ctrl+Space)"), Msg::Voice),
            ("settings", '\u{E713}', tr("Settings (Ctrl+,)"), Msg::Settings),
        ];
        for (i, (key, glyph, name, action)) in buttons.into_iter().enumerate() {
            let rect = button_rect(bar, i);
            let lit = if key == "quick" && self.quick.is_some() {
                Some((hex(0xf59e0b), hex(0xfbbf24)))
            } else if key == "attach" && !data.attachments.is_empty() {
                let accent = ui.theme().accent;
                Some((accent, accent))
            } else {
                None
            };
            if let Some((bg, fg)) = lit {
                ui.fill(rect, 12.0, bg.with_alpha(0.2));
                let id = ui.make_id(key);
                let mut spec = Spec::clickable(Role::Button, name, action);
                spec.tooltip = Some(name.to_owned());
                let r = ui.widget(id, rect, spec);
                style::glyph(ui, glyph, rect.center(), 16.0, fg);
                style::focus_ring(ui, &r, 12.0);
                continue;
            }
            style::icon(ui, key, rect, glyph, 16.0, name, action);
            if key == "settings" {
                let dot = marks::prefix_tone("settings:")
                    .or_else(|| crate::shell::updater::has_offer().then_some(marks::Tone::Updated));
                if let Some(tone) = dot {
                    marks::dot(ui, rect.right() - 9.0, rect.y + 9.0, tone);
                }
            }
        }
        response
    }

    /// Height of the suggestion list, zero when it is closed.
    fn dropdown_h(&self) -> f32 {
        let s = &self.suggestions;
        if !self.suggesting() {
            return 0.0;
        }
        let head = if s.best > 0 { HEADER + s.best as f32 * BEST_H + 13.0 } else { 0.0 };
        let rest = (s.rows.len() - s.best) as f32;
        16.0 + head + rest * (BEST_H + 4.0) - if rest > 0.0 { 4.0 } else { 13.0 }
    }

    pub(super) fn paint_suggestions(&mut self, ui: &mut Ui<'_, Msg>, areas: &Areas) {
        if !self.suggesting() {
            return;
        }
        let p = Palette::of(ui.theme());
        let h = self.dropdown_h();
        let panel = Rect::new(areas.bar.x, areas.bar.bottom() + 8.0, areas.bar.w, h);
        let shadow = ui.theme().shadow_popup;
        ui.shadow(panel, 16.0, &shadow);
        ui.block(panel, "suggestions");
        ui.fill(panel, 16.0, p.surface1);
        ui.stroke(panel, 16.0, 1.0, p.tint(0.1));
        let (x, w) = (panel.x + 8.0, panel.w - 16.0);
        let mut y = panel.y + 8.0;
        let best = self.suggestions.best;
        if best > 0 {
            let slash = self.suggestions.rows[0].title.starts_with('/');
            let title = if slash { tr("Commands") } else { tr("Best match") }.to_uppercase();
            let head = Rect::new(x + 22.0, y, w - 44.0, HEADER);
            style::label(ui, &title, head, text(11.0, 600), p.ink4);
            style::right(ui, tr("tab — complete, enter — run"), head, text(11.0, 400), p.ink5);
            y += HEADER;
        }
        let query = self.editor.editor.text();
        let selected = self.selected;
        for (i, row) in self.suggestions.rows.iter().enumerate() {
            if i == best && best > 0 {
                ui.fill(Rect::new(x + 4.0, y + 6.0, w - 8.0, 1.0), 0.0, p.tint(0.06));
                y += 13.0;
            }
            let rect = Rect::new(x + 4.0, y, w - 8.0, BEST_H);
            // Windows tools keep their glyph here.
            let icon = self.row_icons.of(row).filter(|_| !matches!(row.intent, Intent::Tool(_)));
            ui.with_id(&i, |ui| paint_suggestion(ui, row, icon, rect, i, i == selected, query.trim()));
            y += if i < best { BEST_H } else { BEST_H + 4.0 };
        }
    }

    pub(super) fn paint_popups(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        data: &ChatData<'_>,
        areas: &Areas,
        bounds: Rect,
    ) -> (super::history::Outcome, bool) {
        if self.models_open && !data.provider.is_empty() {
            self.models.paint(ui, data, self.chip, bounds);
        }
        let mut quick_again = false;
        if let Some(panel_state) = &mut self.quick {
            quick_again = paint_quick(ui, panel_state, areas, bounds);
        }
        let history = if self.history_open { self.paint_history(ui, data, bounds) } else { Default::default() };
        (history, quick_again)
    }

    /// The edge tabs that open the companion panel on their side.
    pub(super) fn paint_arrows(&self, ui: &mut Ui<'_, Msg>, bounds: Rect) {
        if self.hub.visible && self.side.is_none() {
            return;
        }
        let p = if self.hub.visible { super::hub::window_palette(ui) } else { Palette::of(ui.theme()) };
        for (left, key, name) in
            [(true, "side-left", tr("Widgets (left)")), (false, "side-right", tr("Widgets (right)"))]
        {
            let open = self.side.is_some() && !self.panel.companion && self.side_left == left;
            let x = if left { 0.0 } else { bounds.w - 20.0 };
            let rect = Rect::new(x, bounds.h / 2.0 - 24.0, 20.0, 48.0);
            let r = style::hit(ui, key, rect, name, Msg::ToggleSide(left));
            let wide = Rect::new(if left { x - 12.0 } else { x }, rect.y, rect.w + 12.0, rect.h);
            ui.clip(rect, 0.0, |ui| {
                let lit = self.side.filter(|_| open).map(super::drawer::accent);
                ui.fill(wide, 12.0, lit.map_or(p.surface1, |c| c.0));
                ui.stroke(wide, 12.0, 1.0, lit.map_or(p.tint(if r.hovered { 0.3 } else { 0.1 }), |c| c.1));
            });
            let glyph = if left != open { '\u{E76B}' } else { '\u{E76C}' };
            style::glyph(ui, glyph, rect.center(), 10.0, if r.hovered || open { p.ink1 } else { p.ink4 });
            style::focus_ring(ui, &r, 12.0);
        }
    }
}

/// The lightning button: user aliases and inline creation/editing form.
fn paint_quick(ui: &mut Ui<'_, Msg>, panel_state: &mut AliasesPanel, areas: &Areas, bounds: Rect) -> bool {
    let (w, h) = panel_state.size_dip();
    // The old dropdown: `right-4 mt-2`, as tall as its content up to the window's edge.
    let w = (w as f32).min(bounds.w - 32.0);
    let x = (areas.bar.right() - 16.0 - w).clamp(8.0, (bounds.w - w - 8.0).max(8.0));
    let y = areas.bar.bottom() + 8.0;
    let h = if panel_state.is_dropdown_list() { panel_state.dropdown_height(ui, w) } else { h as f32 };
    let panel = Rect::new(x, y, w, h.min(bounds.h - y - 16.0).max(140.0));

    let outside = ui.make_id("quick-outside");
    ui.widget(outside, bounds, Spec { focusable: false, ..Spec::clickable(Role::Pane, "", Msg::ToggleQuick) });
    // The lightning button stays above the click-outside layer, so it keeps its tooltip.
    let anchor = ui.make_id("quick-anchor");
    let mut spec = Spec::clickable(Role::Pane, "", Msg::ToggleQuick);
    spec.focusable = false;
    spec.tooltip = Some(tr("Aliases").to_owned());
    ui.widget(anchor, button_rect(areas.bar, QUICK_BUTTON), spec);
    // `shadow-2xl`: 0 25px 50px -12px.
    let shadow = Shadow { dy: 25.0, blur: 50.0, color: Color::rgba(0.0, 0.0, 0.0, 0.25) };
    ui.shadow(popover::shrink(panel, 12.0), 16.0, &shadow);
    ui.block(panel, "quick");
    let (fill, border) = popover::chrome(ui);
    ui.fill(panel, 16.0, fill);
    ui.stroke(popover::shrink(panel, 0.5), 16.0, 1.0, border);
    ui.with_id("quick-aliases", |ui| panel_state.paint(ui, panel, Msg::Inside))
}

fn paint_suggestion(
    ui: &mut Ui<'_, Msg>,
    row: &Row,
    icon: Option<ImageId>,
    rect: Rect,
    i: usize,
    selected: bool,
    query: &str,
) {
    let p = Palette::of(ui.theme());
    let quoted = format!("«{query}»");
    let calc = matches!(row.intent, Intent::Copy(_));
    let (glyph, color, tag) = match (row.group, &row.intent) {
        ("Ask Echo", _) => (None, 0x818cf8, tr("ask Echo")),
        ("Web", _) => (Some('\u{E721}'), 0x60a5fa, tr("web search")),
        _ if calc => (Some('\u{E8EF}'), 0x34d399, tr("calculator")),
        ("Apps", _) => (Some('\u{E71D}'), 0x38bdf8, tr("app")),
        ("Files", _) => (Some('\u{E8A5}'), 0xa3a3a3, tr("file")),
        (_, Intent::Tool(id)) => {
            (Some(echo_core::system_tools::by_id(id).map_or('\u{E713}', |t| t.glyph)), 0x38bdf8, tr("Windows tool"))
        }
        ("Aliases and projects", _) => (Some('\u{E945}'), 0xfbbf24, tr("alias")),
        _ => (Some('\u{E756}'), 0xc084fc, tr("command")),
    };
    let (title, detail) = match row.group {
        "Ask Echo" => (tr("Ask Echo"), quoted.as_str()),
        "Web" if matches!(row.intent, Intent::Target(_)) || row.detail == quoted => {
            (tr("Search the web"), quoted.as_str())
        }
        _ => (row.title.as_str(), row.detail.as_str()),
    };
    let id = ui.make_id("suggestion");
    let mut spec = Spec::clickable(Role::ListItem, title, Msg::Suggest(i));
    spec.selected = selected;
    let r = ui.widget(id, rect, spec);
    if selected {
        ui.fill(rect, 12.0, p.over(0x2563eb, 0.35));
        ui.stroke(rect, 12.0, 1.0, p.over(0x3b82f6, 0.4));
    } else if r.hovered {
        ui.fill(rect, 12.0, p.tint(0.05));
    }
    let at = Point::new(rect.x + 22.0, rect.center().y);
    match (icon, glyph) {
        (Some(image), _) => {
            ui.image(image, Rect::new(at.x - ROW_ICON / 2.0, at.y - ROW_ICON / 2.0, ROW_ICON, ROW_ICON))
        }
        (None, Some(g)) => style::glyph(ui, g, at, 16.0, hex(color)),
        (None, None) => style::sparkles(ui, at, 17.0, hex(color)),
    }
    let tag_w = style::width_of(ui, tag, text(11.0, 400)) + 18.0;
    let chip = Rect::new(rect.right() - 14.0 - tag_w, rect.center().y - 11.0, tag_w, 22.0);
    ui.fill(chip, 6.0, p.tint(0.04));
    ui.stroke(chip, 6.0, 1.0, p.tint(0.1));
    style::centered(ui, tag, chip, text(11.0, 400), p.ink4);
    let room = (chip.x - rect.x - 56.0).max(0.0);
    let title_w = style::width_of(ui, title, text(13.0, 600)).min(room);
    let x = rect.x + 40.0;
    style::label(ui, title, Rect::new(x, rect.y, title_w, rect.h), text(13.0, 600), p.ink1);
    let rest = Rect::new(x + title_w + 9.0, rect.y, (room - title_w - 9.0).max(0.0), rect.h);
    style::label(ui, detail, rest, text(11.5, 400), p.ink4);
}
