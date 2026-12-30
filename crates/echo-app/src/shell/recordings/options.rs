//! What the gear shows: how old audio goes, offering to record calls and the import.

use echo_core::i18n::tr;
use echo_ui::{Point, Rect, Role, Spec, TextAlign, Ui};

use super::menu::keep_label;
use super::{Do, Menu, RecordingsPage};
use crate::shell::settings_look::{
    aligned, button_a11y, icon, input_box, mono_of, put, ring, style, toggle_switch, wrap_lines, Look, Mark,
};
use crate::shell::settings_ui::{draw_group, RowSpec};

impl RecordingsPage {
    pub(super) fn options<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        view: Rect,
        noop: &A,
        actions: &mut Vec<Do>,
    ) {
        self.options_view = view;
        let pad = if view.w < 460.0 { 10.0 } else { 24.0 };
        let w = (view.w - 2.0 * pad).min(640.0);
        let x = view.x + (view.w - w) / 2.0;
        let switch = Point::new(34.0, 20.0);
        let choice = echo_core::recordings::KEEP_DAYS
            .iter()
            .map(|&d| ui.measure(&keep_label(d), &mono_of(12.0)).x.ceil())
            .fold(0.0, f32::max);
        let keep = RowSpec::measure(
            ui,
            w,
            tr("Delete old audio"),
            tr("Applies only to audio files"),
            Point::new(choice + 46.0, 32.0),
            false,
        );
        let offer = RowSpec::measure(
            ui,
            w,
            tr("Offer to record calls"),
            tr("Asks when a call app takes the microphone"),
            switch,
            true,
        );
        let browsers =
            RowSpec::measure(ui, w, tr("Include browsers"), tr("Calls in a browser tab count too"), switch, true);
        let stop = RowSpec::measure(ui, w, tr("Stop when the call ends"), "", switch, true);
        let import_w = ui.measure(tr("Import"), &style(12.0, 500)).x.ceil() + 32.0;
        let import = RowSpec::measure(
            ui,
            w,
            tr("Import old Echo recordings"),
            self.import_status.clone(),
            Point::new(import_w, 32.0),
            false,
        );
        let title = tr("Recording options");
        let title_lines = wrap_lines(ui, title, w, &style(18.0, 600));
        // Three groups with their gaps, and the heading.
        let content = title_lines.len() as f32 * 26.0
            + 14.0
            + keep.height
            + offer.height
            + browsers.height
            + stop.height
            + import.height
            + 3.0 * 20.0
            + 12.0;
        let mut scroll = std::mem::take(&mut self.options_scroll);
        ui.scroll_view(title, view, &mut scroll, content, |ui| {
            let r = ui.alloc(echo_ui::Size::FILL, echo_ui::Size::Fixed(content));
            let band = Rect::new(x, r.y, w, content);
            let mut y = r.y + 12.0;
            for line in &title_lines {
                put(ui, line, Rect::new(x, y, w, 24.0), style(18.0, 600), k.ink1);
                y += 26.0;
            }
            y += 14.0;
            draw_group(ui, k, band, &mut y, None, &[keep.height], |ui, _, area| {
                let c = keep.draw_text(ui, k, area);
                self.keep_select(ui, k, c, noop, actions);
            });
            let on = self.settings.recorder_call_prompt;
            let heights = [offer.height, browsers.height, stop.height];
            draw_group(ui, k, band, &mut y, None, &heights, |ui, i, area| {
                let (spec, value, act, enabled) = match i {
                    0 => (&offer, on, Do::CallPrompt, true),
                    1 => (&browsers, self.settings.recorder_call_prompt_browsers, Do::Browsers, on),
                    _ => (&stop, self.settings.recorder_call_auto_stop, Do::AutoStop, on),
                };
                let c = spec.draw_text(ui, k, area);
                ui.disabled(!enabled, |ui| {
                    if toggle_switch(ui, k, c, &spec.title, value, noop) {
                        actions.push(act);
                    }
                    if !enabled {
                        ui.fill(c, 10.0, k.card.with_alpha(0.55));
                    }
                });
            });
            draw_group(ui, k, band, &mut y, None, &[import.height], |ui, _, area| {
                let c = import.draw_text(ui, k, area);
                ui.disabled(self.importing, |ui| {
                    if button_a11y(ui, k, c, tr("Import"), tr("Import old Echo recordings"), noop) {
                        actions.push(Do::ImportOld);
                    }
                });
            });
        });
        self.options_scroll = scroll;
    }

    fn keep_select<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, rect: Rect, noop: &A, actions: &mut Vec<Do>) {
        let current = keep_label(self.settings.recorder_keep_audio_days);
        let id = ui.make_id("keep-days");
        let mut spec = Spec::clickable(Role::ComboBox, tr("Delete old audio"), noop.clone());
        spec.value = Some(current.clone());
        spec.expanded = Some(self.menu == Some(Menu::KeepDays));
        let r = ui.widget(id, rect, spec);
        input_box(ui, k, rect);
        let text = Rect::new(rect.x + 10.0, rect.y, rect.w - 34.0, rect.h);
        aligned(ui, &current, text, mono_of(12.0), k.ink1, TextAlign::Start);
        icon(ui, Mark::ChevronDown, Point::new(rect.right() - 14.0, rect.center().y), 12.0, k.ink4);
        ring(ui, &r, 8.0);
        if self.menu == Some(Menu::KeepDays) || r.clicked {
            self.anchor = rect;
        }
        if r.clicked {
            actions.push(Do::Menu(Some(Menu::KeepDays)));
        }
    }
}
