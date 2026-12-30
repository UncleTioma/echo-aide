use std::sync::Arc;

use echo_core::{
    i18n::tr,
    settings_form::{self as form, format_bytes_auto, Context, Id, TTS_VOICES},
};
use echo_ui::{Point, PopupRequest, Rect, SliderSpec, TextAlign, Ui};
use echo_voice::recorder::RecordingActivity;
use echo_voice::stt::choice::stt_models;
use echo_voice::tts::{
    sink::PlayerSink,
    voices::{normalize_voice_id, VoicePaths},
    PiperConfig, PiperSynth, Speaker, TtsEvent,
};

use super::super::settings_look::{
    aligned, button, button_a11y, primary_button, put, style, style_of, toggle_switch, wrap_lines, Look,
};
use super::fetch::Status;
use super::sections::{
    download_action_label, download_extra_height, draw_download_footer, draw_group, draw_segmented, segmented_width,
    select_width, Advanced, RowSpec, PAD_X,
};
use super::SettingsPage;

pub(super) fn stt_model_choices(cx: &Context) -> Vec<(String, String)> {
    stt_models()
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let status = if cx.stt_installed[i] { tr("installed") } else { m.size };
            (m.id.to_string(), format!("{} \u{00b7} {status}", m.name))
        })
        .collect()
}

impl SettingsPage {
    pub(super) fn draw_voice<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        popups: &mut Vec<(Id, PopupRequest)>,
        noop: &A,
    ) {
        let w = band.w;
        if self.runtime_missing || self.runtime_forced {
            let btn_txt = tr("Get it from Microsoft");
            let btn_w = (ui.measure(btn_txt, &style(12.0, 500)).x.ceil() + 26.0).max(96.0);
            let runtime_desc = tr(
                "Speech recognition, voices and the local AI on this PC need it. After installing it nothing has to be restarted",
            );
            let r_runtime = RowSpec::measure(
                ui,
                w,
                tr("Microsoft Visual C++ library"),
                runtime_desc,
                Point::new(btn_w, 32.0),
                false,
            );
            draw_group(ui, k, band, y, None, &[r_runtime.height], |ui, _, area| {
                let c = r_runtime.draw_text(ui, k, area);
                if primary_button(ui, k, c, btn_txt, btn_txt, noop) {
                    self.open_url(echo_platform::vc_runtime::DOWNLOAD_URL);
                }
            });
        }
        let speech_active = self.speech_state.as_ref().is_some_and(|s| s.status.is_active());
        if !self.context.stt_ready && !speech_active {
            let t1 = tr("The speech model is not downloaded yet");
            let t2 = tr("Without it, Echo cannot hear you. It downloads in the background.");
            let lines = wrap_lines(ui, t2, w - 32.0, &style_of(12.0));
            let h = 16.0 + 20.0 + 8.0 + lines.len() as f32 * 16.0 + 12.0 + 32.0 + 16.0;
            let banner = Rect::new(band.x, *y, w, h);
            ui.fill(banner, 12.0, k.surface_voice);
            ui.stroke(banner, 12.0, 1.0, k.input_line);
            let mut by = banner.y + 16.0;
            put(ui, t1, Rect::new(banner.x + 16.0, by, w - 32.0, 20.0), style(13.0, 500), k.ink1);
            by += 26.0;
            for line in &lines {
                put(ui, line, Rect::new(banner.x + 16.0, by, w - 32.0, 16.0), style_of(12.0), k.ink4);
                by += 16.0;
            }
            by += 10.0;
            let dl_txt = tr("Download");
            let dl_w = (ui.measure(dl_txt, &style(12.0, 500)).x.ceil() + 26.0).max(96.0);
            if primary_button(ui, k, Rect::new(banner.x + 16.0, by, dl_w, 30.0), dl_txt, dl_txt, noop) {
                self.press(Id::SttDownload);
            }
            *y += h + 20.0;
        }

        let mic_opts = form::choices(Id::Microphone, &self.settings, &self.context);
        let mic_w = select_width(ui, &mic_opts, w * 0.48);
        let mic_missing = !self.settings.input_device.is_empty()
            && !self.context.microphones.iter().any(|(id, _)| id == &self.settings.input_device);
        let mic_desc = if mic_missing { tr("Saved microphone is not connected — using Windows default") } else { "" };
        let r_mic = RowSpec::measure(ui, w, tr("Microphone"), mic_desc, Point::new(mic_w, 32.0), false);

        let stt_opts = form::choices(Id::SttEngine, &self.settings, &self.context);
        let stt_w = segmented_width(ui, &stt_opts);
        let engine = self.settings.stt_engine.clone();
        let engine = engine.as_str();
        let recommended = if self.context.has_nvidia_gpu { "whisper-turbo" } else { "parakeet" };
        let stt_model = stt_models().iter().find(|m| m.id == engine);
        let stt_idx = usize::from(engine == "whisper-turbo");
        let stt_installed = self.context.stt_installed[stt_idx];
        let mut stt_desc = Vec::new();
        if engine == recommended {
            stt_desc.push(tr("Recommended for your PC").to_string());
        }
        if !self.context.has_nvidia_gpu && engine == "whisper-turbo" {
            stt_desc.push(tr("Without an NVIDIA GPU, recognition will be slow").to_string());
        }
        let needs_dl = stt_model.is_some() && !self.context.stt_ready && (!stt_installed || speech_active);
        if let Some(m) = stt_model.filter(|_| needs_dl && !speech_active) {
            stt_desc.push(format!("{} {}", tr("Download required:"), m.size));
        }
        let stt_hint = stt_desc.join("\n");
        let r_stt_base = RowSpec::measure(ui, w, tr("Speech recognition"), &stt_hint, Point::new(stt_w, 32.0), false);
        let stt_extra = if needs_dl { download_extra_height(ui, w, self.speech_state.as_ref()) } else { 0.0 };
        let stt_h = r_stt_base.height + if needs_dl { 36.0 + stt_extra } else { 0.0 };

        let stt_lang_opts = form::choices(Id::SttLanguage, &self.settings, &self.context);
        let stt_lang_w = select_width(ui, &stt_lang_opts, w * 0.45);
        let r_stt_lang = RowSpec::measure(
            ui,
            w,
            tr("Recognition language"),
            tr("Parakeet supports automatic bilingual EN + UK detection."),
            Point::new(stt_lang_w, 32.0),
            false,
        )
        .feature("settings:voice.stt_language");

        draw_group(ui, k, band, y, Some(tr("Listening")), &[r_mic.height, stt_h, r_stt_lang.height], |ui, i, area| {
            match i {
                0 => {
                    let c = r_mic.draw_text(ui, k, area);
                    if let Some(p) = self.draw_select(ui, k, Id::Microphone, tr("Microphone"), c, &mic_opts) {
                        popups.push(p);
                    }
                }
                1 => {
                    let mut text_area = area;
                    if needs_dl {
                        text_area.h -= 36.0 + stt_extra;
                    }
                    let c = r_stt_base.draw_text(ui, k, text_area);
                    ui.push_id(&Id::SttEngine);
                    if let Some(val) = draw_segmented(ui, k, c.right(), c.center().y, &stt_opts, engine, noop) {
                        self.change(|s| form::set_value(Id::SttEngine, s, &val));
                    }
                    ui.pop_id();
                    if needs_dl {
                        let dl_txt = download_action_label(self.speech_state.as_ref());
                        let dl_w = (ui.measure(dl_txt, &style(12.0, 500)).x.ceil() + 26.0).max(96.0);
                        let dl_r = Rect::new(area.x + PAD_X, area.bottom() - stt_extra - 42.0, dl_w, 28.0);
                        let pressed = if speech_active {
                            button(ui, k, dl_r, dl_txt, noop)
                        } else {
                            primary_button(ui, k, dl_r, dl_txt, dl_txt, noop)
                        };
                        if pressed {
                            self.press(Id::SttDownload);
                        }
                        if let Some(st) = &self.speech_state {
                            draw_download_footer(ui, k, area, st);
                        }
                    }
                }
                _ => {
                    let c = r_stt_lang.draw_text(ui, k, area);
                    if let Some(p) =
                        self.draw_select(ui, k, Id::SttLanguage, tr("Recognition language"), c, &stt_lang_opts)
                    {
                        popups.push(p);
                    }
                }
            }
        });

        let voice_opts = form::choices(Id::TtsVoice, &self.settings, &self.context);
        let voice_id = normalize_voice_id(&self.settings.tts_voice);
        let voice_downloaded =
            self.context.downloaded_voices.iter().any(|v| v == voice_id || v == &self.settings.tts_voice);
        let tts_needs_dl = !self.context.piper_ready || !voice_downloaded;
        let tts_active = self.tts_state.as_ref().is_some_and(|s| s.status.is_active());
        let show_dl = tts_needs_dl || tts_active;
        let voice_desc = if !self.voice_notice.is_empty() {
            self.voice_notice.clone()
        } else if tts_needs_dl && !tts_active {
            let mut parts = Vec::new();
            if !self.context.piper_ready {
                parts.push(tr("Piper (~32 MB)").to_string());
            }
            if !voice_downloaded {
                if let Some(meta) = TTS_VOICES.iter().find(|v| v.id == voice_id) {
                    parts.push(format!("{} ({})", meta.name, meta.size));
                }
            }
            if parts.is_empty() {
                String::new()
            } else {
                format!("{} {}", tr("Download required:"), parts.join(" + "))
            }
        } else {
            String::new()
        };
        let prev_txt = tr("Preview");
        let prev_w = (ui.measure(prev_txt, &style(12.0, 500)).x.ceil() + 24.0).max(78.0);
        let dl_txt = download_action_label(self.tts_state.as_ref());
        let dl_a11y = match self.tts_state.as_ref() {
            Some(s) if s.status.is_active() => tr("Cancel voice download"),
            Some(s) if matches!(s.status, Status::Failed(_)) => tr("Retry voice download"),
            _ => tr("Download voice"),
        };
        let dl_w = if show_dl { (ui.measure(dl_txt, &style(12.0, 500)).x.ceil() + 24.0).max(88.0) + 8.0 } else { 0.0 };
        let sel_w = select_width(ui, &voice_opts, (w * 0.48).max(200.0));
        let voice_ctrl_w = sel_w + 8.0 + prev_w + dl_w;
        let r_voice_base = RowSpec::measure(ui, w, tr("Voice"), &voice_desc, Point::new(voice_ctrl_w, 32.0), false);
        let voice_extra = if show_dl { download_extra_height(ui, w, self.tts_state.as_ref()) } else { 0.0 };
        let voice_h = r_voice_base.height + voice_extra;
        let r_speed = RowSpec::measure(ui, w, tr("Speech speed"), "", Point::new(256.0, 38.0), false);
        let speak_opts = form::choices(Id::SpeakReplies, &self.settings, &self.context);
        let speak_w = segmented_width(ui, &speak_opts);
        let r_speak = RowSpec::measure(
            ui,
            w,
            tr("Speak replies"),
            tr("Timers and workflows always speak"),
            Point::new(speak_w, 32.0),
            false,
        );

        draw_group(
            ui,
            k,
            band,
            y,
            Some(tr("Echo Voice")),
            &[voice_h, r_speed.height, r_speak.height],
            |ui, i, area| match i {
                0 => {
                    let mut text_area = area;
                    text_area.h -= voice_extra;
                    let c = r_voice_base.draw_text(ui, k, text_area);
                    let sel_r = Rect::new(c.x, c.y, sel_w, 32.0);
                    ui.disabled(tts_active, |ui| {
                        if let Some(p) = self.draw_select(ui, k, Id::TtsVoice, tr("Voice"), sel_r, &voice_opts) {
                            popups.push(p);
                        }
                    });
                    let prev_r = Rect::new(sel_r.right() + 8.0, c.y, prev_w, 32.0);
                    ui.disabled(self.previewing_voice || tts_active, |ui| {
                        if button(ui, k, prev_r, prev_txt, noop) {
                            self.preview_voice();
                        }
                    });
                    if show_dl {
                        let dl_r = Rect::new(prev_r.right() + 8.0, c.y, dl_w - 8.0, 32.0);
                        if tts_active {
                            if button_a11y(ui, k, dl_r, dl_txt, dl_a11y, noop) {
                                self.cancel_tts_download();
                            }
                        } else if primary_button(ui, k, dl_r, dl_txt, dl_a11y, noop) {
                            self.start_tts_download();
                        }
                        if let Some(st) = self.tts_state.clone() {
                            draw_download_footer(ui, k, area, &st);
                        }
                    }
                }
                1 => {
                    let c = r_speed.draw_text(ui, k, area);
                    let slider_r = Rect::new(c.x, c.y, c.w, 20.0);
                    let spec = SliderSpec { min: 0.8, max: 1.5, step: 0.05 };
                    let sr = ui.slider_at(slider_r, tr("Speech speed"), self.settings.tts_speed as f32, spec);
                    if sr.changed {
                        self.change(|s| form::set_value(Id::TtsSpeed, s, &format!("{:.2}", sr.value)));
                    }
                    let lbl_y = slider_r.bottom() + 2.0;
                    aligned(
                        ui,
                        tr("Slower"),
                        Rect::new(c.x, lbl_y, c.w / 2.0, 16.0),
                        style_of(12.0),
                        k.ink4,
                        TextAlign::Start,
                    );
                    aligned(
                        ui,
                        tr("Faster"),
                        Rect::new(c.x + c.w / 2.0, lbl_y, c.w / 2.0, 16.0),
                        style_of(12.0),
                        k.ink4,
                        TextAlign::End,
                    );
                }
                _ => {
                    let c = r_speak.draw_text(ui, k, area);
                    ui.push_id(&Id::SpeakReplies);
                    let cur = form::value(Id::SpeakReplies, &self.settings);
                    if let Some(val) = draw_segmented(ui, k, c.right(), c.center().y, &speak_opts, &cur, noop) {
                        self.change(|s| form::set_value(Id::SpeakReplies, s, &val));
                    }
                    ui.pop_id();
                }
            },
        );

        let model_opts = stt_model_choices(&self.context);
        let m_w = select_width(ui, &model_opts, w * 0.55);
        let r_model = RowSpec::measure(ui, w, tr("Recognition model"), "", Point::new(m_w, 32.0), false);
        let short_title =
            tr("Short reply is up to {n} characters").replace("{n}", &self.settings.speak_short_max_chars.to_string());
        let r_short = RowSpec::measure(ui, w, short_title, "", Point::new(96.0, 32.0), false);
        let r_chat = RowSpec::measure(ui, w, tr("Open chat when Echo replies"), "", Point::new(34.0, 20.0), true);
        let dir_txt = if self.context.voice_dir_display.is_empty() {
            "%LOCALAPPDATA%\\EchoAide\\voice".to_string()
        } else {
            self.context.voice_dir_display.clone()
        };
        let ch_txt = tr("Change…");
        let ch_w = (ui.measure(ch_txt, &style(12.0, 500)).x.ceil() + 24.0).max(84.0);
        let r_dir = RowSpec::measure(ui, w, tr("Voice models folder"), dir_txt, Point::new(ch_w, 32.0), false);
        let heights = [r_model.height, r_short.height, r_chat.height, r_dir.height];
        let adv = Advanced { band, idx: 2, summary: tr("recognition model, short replies, chat"), heights: &heights };
        self.draw_advanced(ui, k, y, adv, noop, |this, ui, i, area| match i {
            0 => {
                let c = r_model.draw_text(ui, k, area);
                if let Some(p) = this.draw_select(ui, k, Id::SttEngine, tr("Recognition model"), c, &model_opts) {
                    popups.push(p);
                }
            }
            1 => {
                let c = r_short.draw_text(ui, k, area);
                this.draw_text_input(ui, k, Id::ShortChars, tr("Maximum characters"), c);
            }
            2 => {
                let c = r_chat.draw_text(ui, k, area);
                let on = this.settings.open_chat_on_reply;
                if toggle_switch(ui, k, c, tr("Open chat when Echo replies"), on, noop) {
                    this.change(|s| s.open_chat_on_reply = !on);
                }
            }
            _ => {
                let c = r_dir.draw_text(ui, k, area);
                if button(ui, k, c, ch_txt, noop) {
                    this.pick_voice_folder();
                }
            }
        });
    }

    pub(super) fn draw_recorder<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        popups: &mut Vec<(Id, PopupRequest)>,
        noop: &A,
    ) {
        let w = band.w;
        let r_sys = RowSpec::measure(
            ui,
            w,
            tr("Record PC audio"),
            tr("Separate \"Speaker\" track alongside your microphone"),
            Point::new(34.0, 20.0),
            true,
        );
        let r_live = RowSpec::measure(
            ui,
            w,
            tr("Live transcript"),
            tr("Transcript appears as you record"),
            Point::new(34.0, 20.0),
            true,
        );
        draw_group(ui, k, band, y, Some(tr("Recording")), &[r_sys.height, r_live.height], |ui, i, area| {
            let (id, spec) = if i == 0 { (Id::SystemAudio, &r_sys) } else { (Id::LiveText, &r_live) };
            let c = spec.draw_text(ui, k, area);
            let on = form::toggle_field(id, &mut self.settings).is_some_and(|v| *v);
            if toggle_switch(ui, k, c, &spec.title, on, noop) {
                self.change(|s| {
                    if let Some(v) = form::toggle_field(id, s) {
                        *v = !on;
                    }
                });
            }
        });

        let r_anon = RowSpec::measure(
            ui,
            w,
            tr("Anonymize before sending to cloud"),
            tr("Names, phones, and addresses are replaced locally and restored in replies"),
            Point::new(34.0, 20.0),
            true,
        );
        let r_preview = RowSpec::measure(
            ui,
            w,
            tr("Preview text before sending"),
            tr("Review redacted text before each request"),
            Point::new(34.0, 20.0),
            true,
        );
        draw_group(ui, k, band, y, Some(tr("Privacy")), &[r_anon.height, r_preview.height], |ui, i, area| {
            let (id, spec) = if i == 0 { (Id::Anonymize, &r_anon) } else { (Id::Preview, &r_preview) };
            let c = spec.draw_text(ui, k, area);
            let on = form::toggle_field(id, &mut self.settings).is_some_and(|v| *v);
            if toggle_switch(ui, k, c, &spec.title, on, noop) {
                self.change(|s| {
                    if let Some(v) = form::toggle_field(id, s) {
                        *v = !on;
                    }
                });
            }
        });

        let keep_opts = form::choices(Id::KeepAudio, &self.settings, &self.context);
        let keep_w = select_width(ui, &keep_opts, w * 0.4);
        let r_keep = RowSpec::measure(
            ui,
            w,
            tr("Delete old audio"),
            tr("Applies only to audio files"),
            Point::new(keep_w, 32.0),
            false,
        );
        let rec_size = format_bytes_auto(self.context.storage.recordings_bytes);
        let rec_title = tr("Recordings use {size}").replace("{size}", &rec_size);
        let open_txt = tr("Open folder");
        let open_w = (ui.measure(open_txt, &style(12.0, 500)).x.ceil() + 24.0).max(100.0);
        let r_open = RowSpec::measure(ui, w, rec_title, "", Point::new(open_w, 32.0), false);
        draw_group(ui, k, band, y, Some(tr("Storage")), &[r_keep.height, r_open.height], |ui, i, area| match i {
            0 => {
                let c = r_keep.draw_text(ui, k, area);
                if let Some(p) = self.draw_select(ui, k, Id::KeepAudio, tr("Delete old audio"), c, &keep_opts) {
                    popups.push(p);
                }
            }
            _ => {
                let c = r_open.draw_text(ui, k, area);
                if button(ui, k, c, open_txt, noop) {
                    self.press(Id::OpenRecordings);
                }
            }
        });

        let min_txt = tr("min");
        let min_w = ui.measure(min_txt, &style_of(12.0)).x.ceil() + 8.0;
        let r_max = RowSpec::measure(
            ui,
            w,
            tr("Max recording length"),
            tr("Recording stops automatically after this limit"),
            Point::new(96.0 + min_w, 32.0),
            false,
        );
        let engine_opts = form::choices(Id::PrivacyProvider, &self.settings, &self.context);
        let engine_w = select_width(ui, &engine_opts, w * 0.55);
        let r_engine = RowSpec::measure(ui, w, tr("Anonymization engine"), "", Point::new(engine_w, 32.0), false);
        let heights = [r_max.height, r_engine.height];
        let adv = Advanced { band, idx: 3, summary: tr("max length, anonymization engine"), heights: &heights };
        self.draw_advanced(ui, k, y, adv, noop, |this, ui, i, area| {
            if i == 1 {
                let c = r_engine.draw_text(ui, k, area);
                if let Some(p) =
                    this.draw_select(ui, k, Id::PrivacyProvider, tr("Anonymization engine"), c, &engine_opts)
                {
                    popups.push(p);
                }
                return;
            }
            let c = r_max.draw_text(ui, k, area);
            let num_r = Rect::new(c.x, c.y, 96.0, 32.0);
            this.draw_text_input(ui, k, Id::MaxMinutes, tr("Max recording length"), num_r);
            aligned(
                ui,
                min_txt,
                Rect::new(num_r.right() + 8.0, c.y, min_w, 32.0),
                style_of(12.0),
                k.ink4,
                TextAlign::Start,
            );
        });
    }

    pub(super) fn preview_voice(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        if self.previewing_voice {
            return;
        }
        self.voice_notice.clear();
        self.previewing_voice = true;
        let voice_id = self.settings.tts_voice.clone();
        let voice_dir = self.settings.voice_dir.clone();
        let piper_path = self.settings.piper_path.clone();
        let speed = self.settings.tts_speed;
        let sample = if self.settings.language == "uk" { "Привіт, я Ехо." } else { "Hello, I am Echo." };
        let (tx, rx) = std::sync::mpsc::channel();
        self.preview_rx = Some(rx);
        let _ = std::thread::Builder::new().name("echo-tts-preview".into()).spawn(move || {
            let res = (|| -> Result<(), String> {
                let path_env = std::env::var_os("PATH");
                let paths = VoicePaths {
                    data_dir: dir,
                    voice_dir: &voice_dir,
                    piper_path: &piper_path,
                    path_env: path_env.as_deref(),
                };
                let cfg = PiperConfig::new(
                    paths.find_piper().map_err(|e| e.to_string())?,
                    paths.find_model(&voice_id).map_err(|e| e.to_string())?,
                    speed,
                );
                let synth = Arc::new(PiperSynth::new(cfg).map_err(|e| e.to_string())?);
                let sink = PlayerSink::new().map_err(|e| e.to_string())?;
                let (done_tx, done_rx) = std::sync::mpsc::channel();
                let speaker = Speaker::new(synth, sink, RecordingActivity::default(), move |ev| {
                    if matches!(ev, TtsEvent::Finished | TtsEvent::Stopped | TtsEvent::Failed(_)) {
                        let _ = done_tx.send(ev);
                    }
                })
                .map_err(|e| e.to_string())?;
                speaker.speak(sample).map_err(|e| e.to_string())?;
                if let Ok(TtsEvent::Failed(err)) = done_rx.recv_timeout(std::time::Duration::from_secs(15)) {
                    return Err(err);
                }
                Ok(())
            })();
            let _ = tx.send(res);
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
    }
}
