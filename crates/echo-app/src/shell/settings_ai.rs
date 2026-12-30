use echo_brain::llama::ROUTER_MODEL_Q4_BYTES;
use echo_core::{
    i18n::{tr, tr_args},
    settings_form::{self as form, format_bytes_auto, Id, DEEPSEEK_URL, OPENAI_URL},
    textbox::TextBox,
};
use echo_ui::{Point, PopupRequest, Rect, TextAlign, Ui};

use super::super::fetch::Status;
use super::super::settings_look::{
    aligned, button, button_a11y, primary_button, provider_logo, put, status_chip, style, style_of, toggle_switch,
    Look, Tone,
};
use super::super::subscriptions::{chatgpt_chip, claude_chip, claude_note, plan_ready, ClaudeCliUi};
use super::sections::{
    download_action_label, download_extra_height, draw_ai_helper_text, draw_download_footer, draw_group,
    draw_segmented, provider_server_tone, select_width, Advanced, RowSpec, PAD_X,
};
use super::{ServerState, SettingsPage};

struct ProviderCard {
    id: &'static str,
    letter: &'static str,
    color: u32,
    name: &'static str,
    caption: &'static str,
}

const CLOUD: [ProviderCard; 5] = [
    ProviderCard {
        id: "gemini",
        letter: "G",
        color: 0x4f8cff,
        name: "Gemini",
        caption: "Google · fast and affordable",
    },
    ProviderCard {
        id: "chatgpt",
        letter: "C",
        color: 0x19c37d,
        name: "ChatGPT",
        caption: "Subscription-based, no key needed",
    },
    ProviderCard { id: "claude", letter: "C", color: 0xd97757, name: "Claude", caption: "Anthropic · API key" },
    ProviderCard {
        id: "claude_code",
        letter: "CC",
        color: 0xcc785c,
        name: "Claude Code",
        caption: "Local CLI login · no API key needed",
    },
    ProviderCard {
        id: "openai",
        letter: "O",
        color: 0x10a37f,
        name: "OpenAI & compatible",
        caption: "API key · OpenAI-compatible, DeepSeek",
    },
];

const LOCAL: [ProviderCard; 2] = [
    ProviderCard { id: "ollama", letter: "Ol", color: 0x8b5cf6, name: "Ollama", caption: "Local server" },
    ProviderCard { id: "lmstudio", letter: "LM", color: 0xe0589b, name: "LM Studio", caption: "Local server" },
];

impl SettingsPage {
    pub(super) fn draw_ai<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        popups: &mut Vec<(Id, PopupRequest)>,
        noop: &A,
    ) {
        let w = band.w;
        let provider_opts = self.ai_provider_choices();
        let p_w = select_width(ui, &provider_opts, w * 0.48);
        let r_active = RowSpec::measure(
            ui,
            w,
            tr("Default response service"),
            if self.settings.ai_provider == "claude_code" {
                claude_note()
            } else {
                tr("Synced with the model selector pill in chat")
            },
            Point::new(p_w, 32.0),
            false,
        );
        draw_group(ui, k, band, y, Some(tr("Active provider")), &[r_active.height], |ui, _, area| {
            let c = r_active.draw_text(ui, k, area);
            if let Some(p) = self.draw_select(ui, k, Id::Provider, tr("Default response service"), c, &provider_opts) {
                popups.push(p);
            }
        });

        let cloud_heights: Vec<f32> = CLOUD.iter().map(|p| 64.0 + self.expanded_panel_height(p.id)).collect();
        draw_group(ui, k, band, y, Some(tr("Cloud services")), &cloud_heights, |ui, i, area| {
            self.draw_provider_card(ui, k, &CLOUD[i], area, noop);
        });

        self.draw_claude_limits(ui, k, band, y, noop);

        let local_heights: Vec<f32> = LOCAL.iter().map(|p| 64.0 + self.expanded_panel_height(p.id)).collect();
        draw_group(ui, k, band, y, Some(tr("On this PC, offline")), &local_heights, |ui, i, area| {
            self.draw_provider_card(ui, k, &LOCAL[i], area, noop);
        });

        let offline = self.settings.local_model_enabled
            || self.settings.enable_offline_fallback
            || self.settings.ai_provider == "local";
        let r_off = RowSpec::measure(
            ui,
            w,
            tr("Work offline"),
            tr("When internet or primary quota is unavailable, the built-in local model responds instead."),
            Point::new(34.0, 20.0),
            true,
        )
        .feature("settings:ai.local_model_enabled");
        let router_extra = if offline && !self.context.local_model_ready {
            download_extra_height(ui, w, self.local_state.as_ref())
        } else {
            0.0
        };
        let rel_heights: Vec<f32> = if offline { vec![r_off.height, 52.0 + router_extra] } else { vec![r_off.height] };
        draw_group(ui, k, band, y, Some(tr("Reliability")), &rel_heights, |ui, i, area| {
            if i == 0 {
                let c = r_off.draw_text(ui, k, area);
                if toggle_switch(ui, k, c, tr("Work offline"), offline, noop) {
                    self.change(|s| form::set_offline_mode(s, !offline));
                }
            } else {
                self.draw_router_panel(ui, k, area, noop);
            }
        });

        let hist_opts = form::choices(Id::HistoryLimit, &self.settings, &self.context);
        let hist_w = select_width(ui, &hist_opts, 180.0);
        let r_hist = RowSpec::measure(
            ui,
            w,
            tr("Chat history context"),
            tr("Number of recent messages sent to the model (default 50). Longer histories use more tokens and may be trimmed automatically due to provider or local model limits."),
            Point::new(hist_w, 32.0),
            false,
        ).feature("settings:ai.chat_history_limit");
        let fb_opts = form::choices(Id::FallbackProvider, &self.settings, &self.context);
        let fb_w = select_width(ui, &fb_opts, 220.0);
        let r_fb = RowSpec::measure(ui, w, tr("Fallback model"), "", Point::new(fb_w, 32.0), false);
        let r_cpu = RowSpec::measure(
            ui,
            w,
            tr("Run built-in model without GPU"),
            tr("Runs on CPU, slower: a few seconds per reply"),
            Point::new(34.0, 20.0),
            true,
        );
        let heights = [r_hist.height, r_fb.height, r_cpu.height];
        let adv = Advanced { band, idx: 1, summary: tr("chat history, fallback model, CPU mode"), heights: &heights };
        self.draw_advanced(ui, k, y, adv, noop, |this, ui, i, area| match i {
            0 => {
                let c = r_hist.draw_text(ui, k, area);
                if let Some(p) = this.draw_select(ui, k, Id::HistoryLimit, tr("Chat history context"), c, &hist_opts) {
                    popups.push(p);
                }
            }
            1 => {
                let c = r_fb.draw_text(ui, k, area);
                if let Some(p) = this.draw_select(ui, k, Id::FallbackProvider, tr("Fallback model"), c, &fb_opts) {
                    popups.push(p);
                }
            }
            _ => {
                let c = r_cpu.draw_text(ui, k, area);
                let on = this.settings.local_model_allow_cpu;
                if toggle_switch(ui, k, c, tr("Run built-in model without GPU"), on, noop) {
                    this.change(|s| s.local_model_allow_cpu = !on);
                }
            }
        });
    }

    pub(super) fn ai_provider_choices(&mut self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (id, name) in form::PROVIDERS {
            let configured = match id {
                "gemini" | "openai" | "claude" => self.has_key_for(id),
                "chatgpt" => plan_ready(&self.chatgpt_status),
                "claude_code" => self.claude_cli_status == ClaudeCliUi::Ready,
                "ollama" => !self.settings.ollama_endpoint.trim().is_empty(),
                "lmstudio" => !self.settings.lmstudio_endpoint.trim().is_empty(),
                "local" => self.settings.local_model_enabled || self.settings.enable_offline_fallback,
                _ => false,
            };
            if configured || self.settings.ai_provider == id {
                let model = match id {
                    "gemini" => &self.settings.gemini_model,
                    "openai" => &self.settings.openai_model,
                    "claude" => &self.settings.claude_model,
                    "claude_code" => &self.settings.claude_code_model,
                    "chatgpt" => &self.settings.chatgpt_model,
                    "ollama" => &self.settings.ollama_model,
                    "lmstudio" => &self.settings.lmstudio_model,
                    _ => "",
                };
                let model_text = if model.trim().is_empty() { tr("default") } else { model.trim() };
                out.push((id.to_string(), format!("{} \u{00b7} {model_text}", tr(name))));
            }
        }
        out
    }

    fn expanded_panel_height(&self, id: &str) -> f32 {
        if self.expanded_provider.as_deref() != Some(id) {
            return 0.0;
        }
        match id {
            "gemini" | "claude" => 162.0,
            "chatgpt" => self.chatgpt_body_height(),
            "claude_code" => 126.0,
            "openai" => {
                if self.openai_preset() == "custom" {
                    308.0
                } else {
                    186.0
                }
            }
            "ollama" => 222.0 + self.pull_extra_height(),
            "lmstudio" => 122.0,
            _ => 0.0,
        }
    }

    /// Room under "Pull model" for progress, the error text or the success note.
    fn pull_extra_height(&self) -> f32 {
        match self.ollama_state.as_ref().map(|s| &s.status) {
            Some(Status::Failed(_)) => 58.0,
            Some(Status::Done | Status::Cancelled) => 28.0,
            Some(_) => 44.0,
            None => 0.0,
        }
    }

    fn draw_pull<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, band: Rect, y: f32, noop: &A) {
        let active = self.ollama_state.as_ref().is_some_and(|s| s.status.is_active());
        let pull = tr("Pull model");
        let label = if active { tr("Cancel") } else { pull };
        let pw = (ui.measure(label, &style(12.0, 500)).x.ceil() + 24.0).max(100.0);
        let r = Rect::new(band.x, y, pw, 30.0);
        if active {
            if button_a11y(ui, k, r, label, tr("Cancel model download"), noop) {
                self.cancel_ollama_pull();
            }
        } else if primary_button(ui, k, r, pull, pull, noop) {
            self.start_ollama_pull();
        }
        let Some(mut state) = self.ollama_state.clone() else { return };
        // The footer draws inside a card's padding and sticks to the bottom of its area.
        let area = Rect::new(band.x - PAD_X, y + 30.0, band.w + 2.0 * PAD_X, self.pull_extra_height());
        if state.status == Status::Done {
            let text = tr_args("Model {model} downloaded", &[("model", &self.settings.ollama_model)]);
            put(ui, &text, Rect::new(band.x, area.y + 8.0, band.w, 16.0), style_of(11.5), k.ink2);
            return;
        }
        if let Status::Failed(message) = &mut state.status {
            *message = message.chars().take(140).collect();
        }
        draw_download_footer(ui, k, area, &state);
    }

    fn draw_provider_card<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, p: &ProviderCard, area: Rect, noop: &A) {
        let head = Rect::new(area.x, area.y, area.w, 64.0);
        let cy = head.center().y;
        provider_logo(ui, Rect::new(head.x + PAD_X, cy - 14.0, 28.0, 28.0), p.letter, p.color);
        let tx = head.x + PAD_X + 28.0 + 12.0;
        let name = tr(p.name);
        put(ui, name, Rect::new(tx, head.y + 14.0, 260.0, 18.0), style(13.0, 500), k.ink1);
        let (caption, ink) = self.limit_line(p.id).map_or((tr(p.caption), k.ink4), |line| (line, k.warn));
        put(ui, caption, Rect::new(tx, head.y + 34.0, 300.0, 16.0), style_of(12.0), ink);

        let (tone, chip_txt, ok) = match p.id {
            "chatgpt" => chatgpt_chip(&self.chatgpt_status),
            "claude_code" => claude_chip(&self.claude_cli_status),
            "ollama" => {
                let (t, lbl) = provider_server_tone(self.ollama_status);
                (t, tr(lbl), self.ollama_status == ServerState::Online)
            }
            "lmstudio" => {
                let (t, lbl) = provider_server_tone(self.lmstudio_status);
                (t, tr(lbl), self.lmstudio_status == ServerState::Online)
            }
            _ => {
                if self.has_key_for(p.id) {
                    (Tone::Ok, tr("Key added"), true)
                } else {
                    (Tone::Warn, tr("Key required"), false)
                }
            }
        };

        let btn_txt = if ok { tr("Configure") } else { tr("Connect") };
        let btn_w = (ui.measure(btn_txt, &style(12.0, 500)).x.ceil() + 26.0).max(84.0);
        let btn_r = Rect::new(head.right() - PAD_X - btn_w, cy - 15.0, btn_w, 30.0);
        let a11y = format!("{btn_txt} {name}");
        let open = self.expanded_provider.as_deref() == Some(p.id);
        ui.push_id(&("prov-head", p.id));
        let clicked = if ok {
            button_a11y(ui, k, btn_r, btn_txt, &a11y, noop)
        } else {
            primary_button(ui, k, btn_r, btn_txt, &a11y, noop)
        };
        if clicked {
            self.expanded_provider = if open { None } else { Some(p.id.to_string()) };
            if !open && p.id == "claude_code" && self.claude_cli_status == ClaudeCliUi::NotChecked {
                self.refresh_claude_cli();
            }
        }
        status_chip(ui, k, btn_r.x - 10.0, cy, tone, chip_txt);
        ui.pop_id();

        if open {
            let body = Rect::new(area.x, area.y + 64.0, area.w, area.h - 64.0);
            ui.fill(Rect::new(body.x, body.y, body.w, 1.0), 0.0, k.card_line);
            ui.push_id(&("prov-body", p.id));
            self.draw_provider_body(ui, k, p.id, body, noop);
            ui.pop_id();
        }
    }

    fn draw_provider_body<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, id: &'static str, body: Rect, noop: &A) {
        let band = Rect::new(body.x + PAD_X, body.y, body.w - 2.0 * PAD_X, body.h);
        let mut y = body.y + 16.0;
        match id {
            "chatgpt" => self.draw_chatgpt_body(ui, k, band, &mut y, noop),
            "claude_code" => self.draw_claude_code_body(ui, k, band, &mut y, noop),
            "gemini" | "claude" => {
                let lbl = if id == "gemini" { tr("Google API key") } else { tr("Anthropic API key") };
                self.draw_key_editor(ui, k, (id, lbl), band, &mut y, noop);
                let url = if id == "gemini" {
                    "https://aistudio.google.com/usage"
                } else {
                    "https://console.anthropic.com/settings/keys"
                };
                let link_lbl = if id == "gemini" { tr("Manage quota") } else { tr("Get API key") };
                let lw = (ui.measure(link_lbl, &style(12.0, 500)).x.ceil() + 24.0).max(110.0);
                if button(ui, k, Rect::new(band.x, y, lw, 30.0), link_lbl, noop) {
                    self.open_url(url);
                }
                if id == "gemini" || self.has_key_for(id) {
                    let stored = self.has_key_for(id);
                    let disc_lbl = tr("Disconnect");
                    let dw = (ui.measure(disc_lbl, &style(12.0, 500)).x.ceil() + 24.0).max(96.0);
                    ui.disabled(!stored, |ui| {
                        ui.opacity(if stored { 1.0 } else { 0.5 }, |ui| {
                            if button(ui, k, Rect::new(band.x + lw + 8.0, y, dw, 30.0), disc_lbl, noop) {
                                self.delete_provider_key(id);
                            }
                        });
                    });
                }
            }
            "openai" => {
                let preset = self.openai_preset();
                let opts = vec![
                    ("openai".to_string(), "OpenAI".to_string()),
                    ("deepseek".to_string(), "DeepSeek".to_string()),
                    ("custom".to_string(), tr("Custom server").to_string()),
                ];
                put(ui, tr("Service"), Rect::new(band.x, y, band.w, 16.0), style(11.0, 500), k.ink4);
                y += 22.0;
                if let Some(picked) = draw_segmented(ui, k, band.right(), y + 16.0, &opts, preset, noop) {
                    self.openai_custom = picked == "custom";
                    self.change(|s| match picked.as_str() {
                        "openai" => {
                            s.openai_base_url = OPENAI_URL.into();
                            s.openai_model = "gpt-4o-mini".into();
                        }
                        "deepseek" => {
                            s.openai_base_url = DEEPSEEK_URL.into();
                            s.openai_model = "deepseek-chat".into();
                        }
                        _ => {}
                    });
                    self.provider_texts.remove(&("openai", Id::BaseUrl));
                    self.provider_texts.remove(&("openai", Id::Model));
                }
                y += 42.0;
                self.draw_key_editor(ui, k, ("openai", tr("API key")), band, &mut y, noop);
                if preset == "custom" {
                    self.draw_provider_text(ui, k, ("openai", Id::BaseUrl, tr("API endpoint")), band, &mut y);
                    self.draw_provider_text(ui, k, ("openai", Id::Model, tr("Model name")), band, &mut y);
                }
            }
            "ollama" => {
                self.draw_provider_text(ui, k, ("ollama", Id::Endpoint, tr("Endpoint")), band, &mut y);
                let chk = tr("Check");
                let cw = (ui.measure(chk, &style(12.0, 500)).x.ceil() + 24.0).max(80.0);
                ui.disabled(self.ollama_status == ServerState::Checking, |ui| {
                    if button(ui, k, Rect::new(band.x, y, cw, 30.0), chk, noop) {
                        self.check_server("ollama");
                    }
                });
                y += 40.0;
                self.draw_provider_text(ui, k, ("ollama", Id::Model, tr("Model to download")), band, &mut y);
                self.draw_pull(ui, k, band, y, noop);
            }
            "lmstudio" => {
                self.draw_provider_text(ui, k, ("lmstudio", Id::Endpoint, tr("Endpoint")), band, &mut y);
                let find = tr("Find models");
                let fw = (ui.measure(find, &style(12.0, 500)).x.ceil() + 24.0).max(104.0);
                ui.disabled(self.lmstudio_status == ServerState::Checking, |ui| {
                    if button(ui, k, Rect::new(band.x, y, fw, 30.0), find, noop) {
                        self.check_server("lmstudio");
                    }
                });
            }
            _ => {}
        }
    }

    fn draw_key_editor<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        target: (&'static str, &str),
        band: Rect,
        y: &mut f32,
        noop: &A,
    ) {
        let (provider, label) = target;
        put(ui, label, Rect::new(band.x, *y, band.w, 16.0), style(11.0, 500), k.ink4);
        *y += 20.0;
        let show = self.show_key.get(provider).copied().unwrap_or(false);
        let toggle_lbl = if show { tr("Hide") } else { tr("Show") };
        let tw = (ui.measure(toggle_lbl, &style(12.0, 500)).x.ceil() + 24.0).max(64.0);
        let input_r = Rect::new(band.x, *y, (band.w - tw - 8.0).max(120.0), 32.0);
        let stored = self.has_key_for(provider);
        let placeholder = if stored { tr("Saved — type to replace") } else { tr("Not set") };
        let field = self.provider_texts.entry((provider, Id::ApiKey)).or_default();
        let commit = draw_ai_helper_text(ui, k, label, input_r, field, !show, placeholder);
        let toggle_a11y = if show { tr("Hide key") } else { tr("Show key") };
        if button_a11y(ui, k, Rect::new(input_r.right() + 8.0, *y, tw, 32.0), toggle_lbl, toggle_a11y, noop) {
            self.show_key.insert(provider.to_string(), !show);
        }
        *y += 40.0;
        let conn = tr("Connect");
        let cw = (ui.measure(conn, &style(12.0, 500)).x.ceil() + 26.0).max(90.0);
        let clicked_connect = primary_button(ui, k, Rect::new(band.x, *y, cw, 30.0), conn, conn, noop);
        if commit || clicked_connect {
            self.save_provider_key(provider);
        }
        *y += 40.0;
    }

    fn draw_provider_text<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        target: (&'static str, Id, &str),
        band: Rect,
        y: &mut f32,
    ) {
        let (provider, id, label) = target;
        put(ui, label, Rect::new(band.x, *y, band.w, 16.0), style(11.0, 500), k.ink4);
        *y += 20.0;
        let cur = self.provider_setting_value(provider, id).to_string();
        let field = self.provider_texts.entry((provider, id)).or_insert_with(|| {
            let mut t = TextBox::new();
            t.insert(&cur);
            t
        });
        let input_r = Rect::new(band.x, *y, band.w, 32.0);
        if draw_ai_helper_text(ui, k, label, input_r, field, false, "") {
            let next = field.text().trim().to_string();
            if next != cur {
                self.set_provider_setting(provider, id, &next);
            }
        }
        *y += 40.0;
    }

    fn draw_router_panel<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, area: Rect, noop: &A) {
        let active = self.local_state.as_ref().is_some_and(|s| s.status.is_active());
        let needs_gpu = !self.context.has_nvidia_gpu && !self.settings.local_model_allow_cpu;
        let (tone, chip, text, show_dl) = if active {
            let text = format!("{} · {}", tr("Built-in model (Qwen 1.5B)"), format_bytes_auto(ROUTER_MODEL_Q4_BYTES));
            (Tone::Neutral, tr("Downloading"), text, true)
        } else if needs_gpu {
            (Tone::Warn, tr("NVIDIA GPU required"), tr("Fallback model runs without GPU").to_string(), false)
        } else if self.context.local_model_ready {
            (Tone::Ok, tr("Ready"), tr("Local models downloaded").to_string(), false)
        } else {
            let text =
                format!("{} · {}", tr("Local models need to be downloaded"), format_bytes_auto(ROUTER_MODEL_Q4_BYTES));
            (Tone::Warn, tr("Not ready"), text, true)
        };
        let top = Rect::new(area.x, area.y, area.w, 52.0);
        let cy = top.center().y;
        let st = style_of(11.0);
        let cw = ui.measure(chip, &st).x.ceil() + 28.0;
        status_chip(ui, k, top.x + PAD_X + cw, cy, tone, chip);
        let btn_txt = download_action_label(self.local_state.as_ref());
        let dl_w = if show_dl { (ui.measure(btn_txt, &style(12.0, 500)).x.ceil() + 24.0).max(88.0) } else { 0.0 };
        let tx = top.x + PAD_X + cw + 12.0;
        let tw = (top.right() - PAD_X - dl_w - 12.0 - tx).max(60.0);
        aligned(ui, &text, Rect::new(tx, cy - 8.0, tw, 16.0), style_of(12.0), k.ink4, TextAlign::Start);
        if show_dl {
            let dl_r = Rect::new(top.right() - PAD_X - dl_w, cy - 15.0, dl_w, 30.0);
            if active {
                if button(ui, k, dl_r, btn_txt, noop) {
                    self.cancel_local_download();
                }
            } else if primary_button(ui, k, dl_r, btn_txt, btn_txt, noop) {
                self.start_local_download();
            }
        }
        if !self.context.local_model_ready {
            if let Some(st) = self.local_state.clone() {
                draw_download_footer(ui, k, area, &st);
            }
        }
    }
}
