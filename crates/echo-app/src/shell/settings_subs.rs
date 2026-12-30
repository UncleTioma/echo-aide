//! Bodies of the ChatGPT and Claude Code cards in Settings, AI.

use echo_ui::{Rect, Ui};

use super::super::settings_look::{button, primary_button, put, style, style_of, wrap_lines, Look};
use super::super::subscriptions::{claude_hint, claude_note, plan_news, signed_in_as, ClaudeCliUi};
use super::sections::PAD_X;
use super::SettingsPage;
use echo_core::i18n::tr;

/// Room for the card's body; keep in step with the drawing below.
impl SettingsPage {
    pub(super) fn chatgpt_body_height(&self) -> f32 {
        let st = &self.chatgpt_status;
        let base = if st.signing_in {
            68.0
        } else if st.needs_reauth {
            94.0
        } else if st.signed_in && !st.plan_enabled {
            116.0
        } else if st.signed_in {
            if plan_news(st, &self.settings) {
                182.0
            } else {
                104.0
            }
        } else {
            102.0
        };
        base + if st.last_error.is_empty() { 0.0 } else { 26.0 }
    }

    pub(super) fn draw_chatgpt_body<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        noop: &A,
    ) {
        let st = self.chatgpt_status.clone();
        let width =
            |ui: &mut Ui<'_, A>, text: &str, min: f32| (ui.measure(text, &style(12.0, 500)).x.ceil() + 24.0).max(min);
        if st.signing_in {
            let cancel = tr("Cancel");
            let w = width(ui, cancel, 88.0);
            let text = Rect::new(band.x, *y + 7.0, (band.w - w - 12.0).max(120.0), 18.0);
            put(ui, tr("Complete sign-in in your browser…"), text, style_of(12.0), k.ink2);
            if button(ui, k, Rect::new(band.right() - w, *y, w, 30.0), cancel, noop) {
                self.chatgpt.cancel_sign_in();
            }
            *y += 38.0;
        } else if st.needs_reauth {
            put(ui, tr("ChatGPT session has expired."), Rect::new(band.x, *y, band.w, 18.0), style_of(12.0), k.warn);
            *y += 24.0;
            let again = tr("Sign in again");
            let w = width(ui, again, 110.0);
            if button(ui, k, Rect::new(band.x, *y, w, 30.0), again, noop) {
                self.start_chatgpt_sign_in();
            }
            *y += 38.0;
        } else if st.signed_in && !st.plan_enabled {
            let message = tr("You are signed in, but ChatGPT plan usage is not enabled.");
            for line in wrap_lines(ui, message, band.w, &style_of(12.0)) {
                put(ui, &line, Rect::new(band.x, *y, band.w, 16.0), style_of(12.0), k.warn);
                *y += 18.0;
            }
            *y += 6.0;
            let enable = tr("Enable plan usage");
            let w = width(ui, enable, 140.0);
            if primary_button(ui, k, Rect::new(band.x, *y, w, 30.0), enable, enable, noop) {
                self.start_chatgpt_sign_in();
            }
            let other = tr("Use OpenAI API key");
            let ow = width(ui, other, 130.0);
            if button(ui, k, Rect::new(band.x + w + 8.0, *y, ow, 30.0), other, noop) {
                self.expanded_provider = Some("openai".into());
            }
            *y += 38.0;
        } else if st.signed_in {
            if plan_news(&st, &self.settings) {
                let got = tr("Got it");
                let w = width(ui, got, 74.0);
                let banner = Rect::new(band.x, *y, band.w, 68.0);
                ui.fill(banner, 8.0, k.indigo_soft.with_alpha(0.12));
                ui.stroke(banner, 8.0, 1.0, k.indigo_soft.with_alpha(0.3));
                let tw = (band.w - w - 28.0).max(120.0);
                let title = tr("You're using your ChatGPT plan");
                put(ui, title, Rect::new(band.x + 10.0, *y + 8.0, tw, 18.0), style(12.5, 600), k.ink1);
                let message = tr("Requests go to your ChatGPT plan. Echo charges no separate fee.");
                for (i, line) in wrap_lines(ui, message, tw, &style_of(11.5)).iter().take(2).enumerate() {
                    let at = Rect::new(band.x + 10.0, *y + 28.0 + i as f32 * 16.0, tw, 16.0);
                    put(ui, line, at, style_of(11.5), k.ink2);
                }
                if primary_button(ui, k, Rect::new(banner.right() - w - 10.0, *y + 19.0, w, 30.0), got, got, noop) {
                    self.change(|s| s.chatgpt_plan_seen = true);
                }
                *y += 78.0;
            }
            let out = tr("Sign out");
            let w = width(ui, out, 90.0);
            let text = Rect::new(band.x, *y + 7.0, (band.w - w - 12.0).max(120.0), 18.0);
            put(ui, &signed_in_as(&st.email), text, style_of(12.0), k.ink2);
            if button(ui, k, Rect::new(band.right() - w, *y, w, 30.0), out, noop) {
                self.sign_out_chatgpt();
            }
            *y += 38.0;
            let usage = tr("Usage");
            let w = width(ui, usage, 80.0);
            if button(ui, k, Rect::new(band.x, *y, w, 28.0), usage, noop) {
                self.open_url("https://chatgpt.com/settings/usage");
            }
            *y += 34.0;
        } else {
            let go = tr("Continue with ChatGPT");
            let w = width(ui, go, 160.0);
            if primary_button(ui, k, Rect::new(band.x, *y, w, 30.0), go, go, noop) {
                self.start_chatgpt_sign_in();
            }
            *y += 38.0;
            let note = tr("AI requests will use your ChatGPT Plus or Pro plan. No API key required.");
            for line in wrap_lines(ui, note, band.w, &style_of(11.5)).iter().take(2) {
                put(ui, line, Rect::new(band.x, *y, band.w, 16.0), style_of(11.5), k.ink4);
                *y += 16.0;
            }
        }
        if !st.last_error.is_empty() {
            put(ui, &st.last_error, Rect::new(band.x, *y + 4.0, band.w, 18.0), style_of(11.5), k.danger);
        }
    }

    pub(super) fn draw_claude_code_body<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        noop: &A,
    ) {
        let message = claude_hint(&self.claude_cli_status);
        for line in wrap_lines(ui, message, band.w, &style_of(12.0)).iter().take(2) {
            put(ui, line, Rect::new(band.x, *y, band.w, 16.0), style_of(12.0), k.ink4);
            *y += 18.0;
        }
        *y += 2.0;
        for line in wrap_lines(ui, claude_note(), band.w, &style_of(11.5)).iter().take(2) {
            put(ui, line, Rect::new(band.x, *y, band.w, 16.0), style_of(11.5), k.ink4);
            *y += 16.0;
        }
        *y += 10.0;
        let check = tr("Check");
        let w = (ui.measure(check, &style(12.0, 500)).x.ceil() + 24.0).max(80.0);
        let at = Rect::new(band.x, *y, w.min(band.w - PAD_X), 30.0);
        ui.disabled(self.claude_cli_status == ClaudeCliUi::Checking, |ui| {
            if button(ui, k, at, check, noop) {
                self.refresh_claude_cli();
            }
        });
    }
}
