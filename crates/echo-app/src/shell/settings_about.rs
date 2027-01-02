use std::path::Path;
use std::sync::{Mutex, PoisonError};

use echo_core::{
    i18n::{language, tr, tr_args},
    settings::Settings,
    settings_form::{
        format_bytes_auto, Context, Id, StorageSummary, UnusedStt, AUTO_UPDATE_HINT, RETIRED_VOICES, TTS_VOICES,
    },
    update::{
        desk::{Status, Work},
        notes::has_whats_new,
    },
};
use echo_ui::{Point, Rect, Role, TextAlign, Ui};
use echo_voice::{
    stt::choice::{find_cli_and_model, has_nvidia_gpu, stt_models},
    tts::voices::VoicePaths,
};

use super::super::fetch::local_files;
use super::super::settings_look::{
    aligned, button, button_a11y, hex, primary_button, put, style, style_of, tinted_button, toggle_switch, wrap_lines,
    Look, Tone,
};
use super::super::{services, updater};
use super::sections::{draw_group, Advanced, RowSpec, PAD_X};
use super::{ConfirmKind, Effect, SettingsPage};

impl SettingsPage {
    pub(super) fn draw_about<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, band: Rect, y: &mut f32, noop: &A) {
        let w = band.w;
        let status = updater::status();
        let (state, tone) = update_state(&status, unix_now());
        let auto = tr("Check for updates automatically");
        let r_auto = RowSpec::measure(ui, w, auto, tr(AUTO_UPDATE_HINT), Point::new(34.0, 20.0), true);
        let heights = [98.0, r_auto.height];
        draw_group(ui, k, band, y, None, &heights, |ui, i, area| {
            if i == 0 {
                let badge = Rect::new(area.x + PAD_X, area.y + 16.0, 40.0, 40.0);
                ui.fill(badge, 10.0, hex(0x6366f1));
                aligned(ui, tr("Ec"), badge, style(14.0, 700), hex(0xffffff), TextAlign::Center);
                let tx = badge.right() + 14.0;
                put(ui, tr("Echo Aide"), Rect::new(tx, area.y + 17.0, 220.0, 20.0), style(14.0, 600), k.ink1);
                let ver_label = format!("{} {}", tr("Version"), env!("CARGO_PKG_VERSION"));
                put(ui, &ver_label, Rect::new(tx, area.y + 37.0, 220.0, 16.0), style_of(12.0), k.ink4);

                let width = |ui: &mut Ui<'_, A>, s: &str| ui.measure(s, &style(12.0, 500)).x.ceil() + 28.0;
                let mut right = area.right() - PAD_X;
                if !status.work.is_installing() {
                    let caption = tr("Check for updates");
                    let bw = width(ui, caption);
                    right -= bw;
                    if button(ui, k, Rect::new(right, area.y + 21.0, bw, 30.0), caption, noop) {
                        self.press(Id::CheckUpdates);
                    }
                    right -= 10.0;
                }
                if has_whats_new(&status, env!("CARGO_PKG_VERSION"), language()) {
                    let caption = tr("What's new");
                    let at = Rect::new(right - width(ui, caption), area.y + 21.0, width(ui, caption), 30.0);
                    let pressed = if status.offer.is_some() {
                        primary_button(ui, k, at, caption, caption, noop)
                    } else {
                        button(ui, k, at, caption, noop)
                    };
                    if pressed {
                        self.effects.push(Effect::UpdateCard);
                    }
                }
                let color = match tone {
                    Tone::Ok => k.ok,
                    Tone::Warn => k.accent,
                    Tone::Bad => k.danger,
                    Tone::Neutral => k.ink4,
                };
                let at = Rect::new(area.x + PAD_X, area.y + 70.0, w - 2.0 * PAD_X, 16.0);
                aligned(ui, &state, at, style_of(12.0), color, TextAlign::Start);
                let id = ui.make_id("update-state");
                ui.a11y_text(id, Role::Text, &state, at);
            } else {
                let c = r_auto.draw_text(ui, k, area);
                let on = self.settings.auto_update_enabled;
                if toggle_switch(ui, k, c, auto, on, noop) {
                    self.change(|s| s.auto_update_enabled = !on);
                }
            }
        });

        let st = &self.context.storage;
        let unused_specs: Vec<RowSpec> = st
            .unused_stt
            .iter()
            .map(|u| {
                let title = tr("{name} is unused").replace("{name}", &u.name);
                let desc = tr("Can free {size}. You can download the model again anytime").replace("{size}", &u.size);
                RowSpec::measure(ui, w, title, desc, Point::new(90.0, 30.0), false)
            })
            .collect();
        let mut disk_heights = vec![108.0];
        for us in &unused_specs {
            disk_heights.push(us.height);
        }
        if !self.storage_notice.is_empty() {
            disk_heights.push(36.0);
        }
        let mut delete_file: Option<String> = None;
        let total_str = format_bytes_auto(st.total_bytes());
        let segs = [
            (tr("Models"), st.models_bin_bytes, if k.light { hex(0x4f46e5) } else { hex(0x818cf8) }),
            (tr("Recordings"), st.recordings_bytes, hex(0xf59e0b)),
            (tr("Chats & settings"), st.chats_settings_bytes, hex(0xd4d4d4)),
        ];
        draw_group(ui, k, band, y, Some(tr("Disk usage")), &disk_heights, |ui, i, area| {
            if i == 0 {
                let px = area.x + PAD_X;
                let uses = tr("Echo uses");
                let uw = ui.measure(uses, &style_of(13.0)).x.ceil();
                put(ui, uses, Rect::new(px, area.y + 20.0, uw + 4.0, 18.0), style_of(13.0), k.ink4);
                put(ui, &total_str, Rect::new(px + uw + 8.0, area.y + 13.0, 260.0, 28.0), style(22.0, 600), k.ink1);
                let bar = Rect::new(px, area.y + 50.0, area.w - 2.0 * PAD_X, 8.0);
                ui.fill(bar, 4.0, k.input);
                let total = st.total_bytes();
                if total > 0 {
                    let mut bx = bar.x;
                    for (_, bytes, col) in segs {
                        if bytes == 0 {
                            continue;
                        }
                        let sw = (bar.w * (bytes as f32 / total as f32)).max(4.0).min(bar.right() - bx);
                        ui.fill(Rect::new(bx, bar.y, sw, bar.h), 4.0, col);
                        bx += sw + 2.0;
                    }
                }
                let mut lx = px;
                let ly = area.y + 72.0;
                for (name, bytes, col) in segs {
                    ui.fill(Rect::new(lx, ly + 4.0, 8.0, 8.0), 2.0, col);
                    lx += 14.0;
                    let nw = ui.measure(name, &style_of(12.0)).x.ceil();
                    put(ui, name, Rect::new(lx, ly, nw + 2.0, 16.0), style_of(12.0), k.ink4);
                    lx += nw + 6.0;
                    let sz = format_bytes_auto(bytes);
                    let sw = ui.measure(&sz, &style(12.0, 600)).x.ceil();
                    put(ui, &sz, Rect::new(lx, ly, sw + 2.0, 16.0), style(12.0, 600), k.ink1);
                    lx += sw + 18.0;
                }
            } else if i - 1 < unused_specs.len() {
                let idx = i - 1;
                let c = unused_specs[idx].draw_text(ui, k, area);
                if button_a11y(ui, k, c, tr("Delete"), &unused_specs[idx].title, noop) {
                    delete_file = Some(st.unused_stt[idx].file.clone());
                }
            } else {
                put(
                    ui,
                    &self.storage_notice,
                    Rect::new(area.x + PAD_X, area.y + 10.0, area.w - 2.0 * PAD_X, 16.0),
                    style_of(12.0),
                    k.indigo_soft,
                );
            }
        });
        if let Some(file) = delete_file {
            self.delete_unused_stt(&file);
        }

        let clear_txt = tr("Clear…");
        let clear_w = (ui.measure(clear_txt, &style(12.0, 500)).x.ceil() + 24.0).max(84.0);
        let r_clear = RowSpec::measure(
            ui,
            w,
            tr("Clear all models"),
            tr("Voice and local models will need to be downloaded again. Settings and chats remain"),
            Point::new(clear_w, 30.0),
            false,
        );
        let uninst_txt = tr("Uninstall…");
        let uninst_w = (ui.measure(uninst_txt, &style(12.0, 500)).x.ceil() + 24.0).max(94.0);
        let r_uninst = RowSpec::measure(
            ui,
            w,
            tr("Uninstall Echo Aide"),
            tr("Remove the application and its local data"),
            Point::new(uninst_w, 30.0),
            false,
        );
        let mut open_confirm = None;
        let heights = [r_clear.height, r_uninst.height];
        let adv = Advanced { band, idx: 4, summary: tr("cleanup & uninstall"), heights: &heights };
        self.draw_advanced(ui, k, y, adv, noop, |_, ui, i, area| match i {
            0 => {
                let c = r_clear.draw_text(ui, k, area);
                if button(ui, k, c, clear_txt, noop) {
                    open_confirm = Some(ConfirmKind::ClearModels);
                }
            }
            _ => {
                let c = r_uninst.draw_text(ui, k, area);
                let rose = if k.light { hex(0xbe123c) } else { hex(0xfda4af) };
                let colors = [rose.with_alpha(0.1), rose.with_alpha(0.15), rose.with_alpha(0.45), rose];
                if tinted_button(ui, c, uninst_txt, colors, noop) {
                    open_confirm = Some(ConfirmKind::Uninstall);
                }
            }
        });
        if let Some(kind) = open_confirm {
            self.confirm = Some(kind);
        }
    }

    pub(super) fn delete_unused_stt(&mut self, file: &str) {
        let Some(dir) = self.dir.clone() else { return };
        let voice = services::voice_dir(&dir, &self.settings);
        let mut removed = false;
        for candidate in [voice.join("models").join(file), voice.join(file)] {
            if candidate.is_file() && std::fs::remove_file(&candidate).is_ok() {
                removed = true;
            }
        }
        if removed {
            self.storage_notice.clear();
            self.refresh_context();
        }
    }

    fn clear_all_models(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let voice = services::voice_dir(&dir, &self.settings);
        self.stop_file_downloads();
        for target in [voice.join("models"), dir.join("models"), dir.join("bin").join("llama")] {
            if target.is_dir() {
                let _ = std::fs::remove_dir_all(&target);
            }
        }
        self.storage_notice.clear();
        self.refresh_context();
        self.effects.push(Effect::Changed);
    }

    /// The command line's guarded removal: it quits this instance, restores the taskbar and only
    /// then deletes the data.
    fn uninstall_app(&mut self) {
        if self.dir.is_none() {
            return;
        }
        if echo_platform::quiet::quiet() {
            echo_platform::quiet::blocked("spawn", "self", "--uninstall --purge-data");
            return;
        }
        let spawned = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(["--uninstall", "--purge-data"]).spawn());
        if let Err(e) = spawned {
            self.notice = format!("{}: {e}", tr("Could not uninstall"));
        }
    }

    pub(super) fn confirm_modal<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        bounds: Rect,
        kind: ConfirmKind,
        noop: &A,
    ) {
        ui.modal(bounds, "settings-confirm-backdrop");
        ui.fill(bounds, 0.0, echo_ui::Color::hex(0x000000, 0.7));
        let w = 384.0f32.min(bounds.w - 32.0);
        let (title, body1, body2, act_lbl, is_danger) = match kind {
            ConfirmKind::ClearModels => (
                tr("Clear models and dependencies").to_string(),
                tr("All downloaded Whisper and Piper models will be deleted. Settings and chat history will remain.").to_string(),
                String::new(),
                tr("Clear").to_string(),
                false,
            ),
            ConfirmKind::DeleteHistory => (
                tr("Delete the clipboard history").to_string(),
                tr("Everything Echo stored from the clipboard will be deleted, pinned entries too. The shelf stays.").to_string(),
                String::new(),
                tr("Delete").to_string(),
                false,
            ),
            ConfirmKind::Uninstall => (
                tr("Full Echo Aide removal").to_string(),
                tr("Echo Aide will close. Its executable, shortcuts, startup entry, and local data will be permanently removed.").to_string(),
                tr("This includes your chats, recordings, settings, commands, and downloaded models.").to_string(),
                tr("Uninstall Echo Aide").to_string(),
                true,
            ),
        };
        let l1 = wrap_lines(ui, &body1, w - 40.0, &style_of(12.0));
        let l2 = wrap_lines(ui, &body2, w - 40.0, &style_of(12.0));
        let h = 20.0
            + 24.0
            + 10.0
            + l1.len() as f32 * 16.0
            + if l2.is_empty() { 0.0 } else { 8.0 + l2.len() as f32 * 16.0 }
            + 16.0
            + 42.0
            + 16.0;
        let card = Rect::new(bounds.center().x - w / 2.0, bounds.center().y - h / 2.0, w, h);
        ui.fill(card, 12.0, k.panel);
        ui.stroke(card, 12.0, 1.0, if is_danger { k.danger.with_alpha(0.35) } else { k.line2 });
        let px = card.x + 20.0;
        let mut cy = card.y + 20.0;
        put(ui, &title, Rect::new(px, cy, w - 40.0, 20.0), style(14.0, 700), if is_danger { k.danger } else { k.warn });
        cy += 30.0;
        for line in &l1 {
            put(ui, line, Rect::new(px, cy, w - 40.0, 16.0), style_of(12.0), k.ink2);
            cy += 16.0;
        }
        if !l2.is_empty() {
            cy += 8.0;
            for line in &l2 {
                put(ui, line, Rect::new(px, cy, w - 40.0, 16.0), style_of(12.0), k.ink4);
                cy += 16.0;
            }
        }
        let fy = card.bottom() - 48.0;
        ui.fill(Rect::new(px, fy, w - 40.0, 1.0), 0.0, k.tint(0.1));
        let act_w = (ui.measure(&act_lbl, &style(12.0, 600)).x.ceil() + 28.0).max(90.0);
        let act_r = Rect::new(card.right() - 20.0 - act_w, fy + 10.0, act_w, 30.0);
        let can_txt = tr("Cancel");
        let can_w = (ui.measure(can_txt, &style(12.0, 500)).x.ceil() + 24.0).max(74.0);
        let can_r = Rect::new(act_r.x - 8.0 - can_w, fy + 10.0, can_w, 30.0);
        if button(ui, k, can_r, can_txt, noop) {
            self.confirm = None;
        }
        let accent = hex_pair(k.light, 0xbe123c, 0xe11d48, 0x92400e, 0xd97706, is_danger);
        if tinted_button(ui, act_r, &act_lbl, [accent, accent, accent, hex(0xffffff)], noop) {
            self.confirm = None;
            match kind {
                ConfirmKind::ClearModels => self.clear_all_models(),
                ConfirmKind::DeleteHistory => super::super::clip::request_wipe(),
                ConfirmKind::Uninstall => self.uninstall_app(),
            }
        }
    }
}

fn hex_pair(light: bool, dl: u32, dd: u32, wl: u32, wd: u32, danger: bool) -> echo_ui::Color {
    hex(match (danger, light) {
        (true, true) => dl,
        (true, false) => dd,
        (false, true) => wl,
        (false, false) => wd,
    })
}

/// The state of the updates in one line.
fn update_state(status: &Status, now: i64) -> (String, Tone) {
    let with = |text: &str, e: &str| (format!("{}: {e}", tr(text)), Tone::Bad);
    match (&status.work, &status.offer) {
        (Work::Checking, _) => (tr("Checking…").into(), Tone::Neutral),
        (Work::CheckFailed(e), _) => with("Could not check for updates", e),
        (Work::NothingPublished, _) => (tr("There are no updates on the server yet").into(), Tone::Neutral),
        (Work::InstallFailed(e), Some(_)) => with("Update failed", e),
        (Work::Downloading(p), _) => (tr_args("Downloading {percent}%", &[("percent", &p.to_string())]), Tone::Neutral),
        (Work::Verifying, _) => (tr("Checking the file…").into(), Tone::Neutral),
        (Work::Waiting, _) => (tr("Waiting for the recording to end…").into(), Tone::Neutral),
        (Work::Restarting, _) => (tr("Restarting Echo…").into(), Tone::Neutral),
        (_, Some(m)) => (tr_args("Echo {version} is available", &[("version", &m.version)]), Tone::Warn),
        _ => match (&status.failed, status.checked_at) {
            (Some(v), Some(_)) if status.skipped => (
                tr_args("Echo {version} did not start on this PC and is not offered", &[("version", v)]),
                Tone::Neutral,
            ),
            (_, Some(at)) => {
                let tz = super::super::slash_exec::local_tz_offset_secs(now);
                let when = checked_at(at + tz, now + tz);
                (format!("{} · {when}", tr("Newest version")), Tone::Ok)
            }
            _ => (tr("Not checked yet").into(), Tone::Neutral),
        },
    }
}

/// Both in seconds of the local clock.
fn checked_at(at: i64, now: i64) -> String {
    let text = echo_platform::timefmt::format_unix_millis(at.max(0) as u64 * 1000);
    let (day, month, time) = (&text[8..10], &text[5..7], &text[11..16]);
    if at.div_euclid(86_400) == now.div_euclid(86_400) {
        tr_args("checked at {time}", &[("time", time)])
    } else {
        tr_args("checked on {date} at {time}", &[("date", &format!("{day}.{month}")), ("time", time)])
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries.flatten().map(|e| dir_size(&e.path())).sum()
}

/// The sizes last measured: shown at once while they are measured again.
static SIZES: Mutex<Option<StorageSummary>> = Mutex::new(None);

/// Everything the panel shows about this machine. Walks the model, chat and recording folders:
/// call it on a worker.
pub fn machine_context(dir: &Path, s: &Settings, microphones: Vec<(String, String)>) -> Context {
    let storage = storage_summary(dir, s);
    *SIZES.lock().unwrap_or_else(PoisonError::into_inner) = Some(storage.clone());
    Context { storage, ..light_context(dir, s, microphones) }
}

/// The same from a few file checks, with the sizes of the last full walk.
pub fn light_context(dir: &Path, s: &Settings, microphones: Vec<(String, String)>) -> Context {
    let voice = services::voice_dir(dir, s);
    let models_dir = voice.join("models");
    let path_env = std::env::var_os("PATH");
    let models = stt_models();
    let stt_installed = [
        find_cli_and_model(&models_dir, &models[0], path_env.as_deref()).1.is_some(),
        find_cli_and_model(&models_dir, &models[1], path_env.as_deref()).1.is_some(),
    ];
    let stt_ready = services::stt_ready(&voice, &s.stt_engine);
    let gpu = has_nvidia_gpu();
    let piper_ready = VoicePaths {
        data_dir: dir.to_path_buf(),
        voice_dir: s.voice_dir.trim(),
        piper_path: &s.piper_path,
        path_env: path_env.as_deref(),
    }
    .find_piper()
    .is_ok();
    let downloaded_voices = TTS_VOICES
        .iter()
        .chain(&RETIRED_VOICES)
        .filter(|v| {
            let onnx = format!("{}.onnx", v.id);
            let json = format!("{}.onnx.json", v.id);
            [&models_dir, &voice, &dir.join("models")]
                .into_iter()
                .any(|d| d.join(&onnx).is_file() && d.join(&json).is_file())
        })
        .map(|v| v.id.to_string())
        .collect();
    let voice_opt = (!s.voice_dir.trim().is_empty()).then_some(voice.as_path());
    let (server, model) = local_files(dir, voice_opt, gpu);
    let local_model_ready = server.is_some() && model.is_some();

    Context {
        microphones,
        stt_ready,
        has_nvidia_gpu: gpu,
        stt_installed,
        piper_ready,
        downloaded_voices,
        local_model_ready,
        voice_dir_display: voice.to_string_lossy().into_owned(),
        storage: SIZES.lock().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_default(),
        ides: Vec::new(),
    }
}

fn storage_summary(dir: &Path, s: &Settings) -> StorageSummary {
    let voice = services::voice_dir(dir, s);
    let models_dir = voice.join("models");
    let models = stt_models();
    let mut models_bin_bytes = dir_size(&voice) + dir_size(&dir.join("bin"));
    if models_dir != dir.join("models") && voice != dir.join("models") {
        models_bin_bytes = models_bin_bytes.saturating_add(dir_size(&dir.join("models")));
    }
    let recordings_bytes = dir_size(&dir.join("recordings"));
    let mut chats_settings_bytes = dir_size(&dir.join("chats"));
    for file in ["settings.json", "workflows.json", "quotas.json", "secrets.json"] {
        chats_settings_bytes = chats_settings_bytes.saturating_add(dir_size(&dir.join(file)));
    }
    let mut unused_stt = Vec::new();
    for m in models {
        if m.id == s.stt_engine {
            continue;
        }
        let path = [models_dir.join(m.file), voice.join(m.file)].into_iter().find(|p| p.is_file());
        if let Some(p) = path {
            let bytes = dir_size(&p);
            if bytes > 0 {
                unused_stt.push(UnusedStt {
                    id: m.id.to_string(),
                    name: m.name.to_string(),
                    size: format_bytes_auto(bytes),
                    file: m.file.to_string(),
                });
            }
        }
    }
    StorageSummary { models_bin_bytes, recordings_bytes, chats_settings_bytes, unused_stt }
}
