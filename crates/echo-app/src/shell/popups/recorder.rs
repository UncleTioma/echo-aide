//! Bar popup for the voice recorder (ported from `RecorderPopup.tsx` + `bar.css`).

use echo_core::bar_actions::RecorderChip;
use echo_core::chat::feed::wrap_plain;
use echo_core::i18n::{tr, tr_args};
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};
use echo_voice::recorder::Status;

use super::super::actions_view::{ActionMsg, ActionsData, RecentRecordingView, RecorderView};
use super::super::settings_look::wrap_lines;
use super::super::view::Msg;
use super::{button, lucide, text, Icon, RADIUS};

const WIDTH: f32 = 320.0;
const PAD: f32 = 16.0;
const GAP: f32 = 14.0;
const INNER_W: f32 = WIDTH - PAD * 2.0;
const HEADER_H: f32 = 34.0;
const LINE_H: f32 = 16.0;
// The muted-replies note takes two lines beside the link, as in old Echo.
const FOOTER_H: f32 = 32.0;
const RECENT_CAP: usize = 3;
const BTN_PRIMARY: u32 = 0xe11d48;
const BTN_PRIMARY_HOVER: u32 = 0xf43f5e;

fn is_active(chip: RecorderChip) -> bool {
    matches!(chip, RecorderChip::Recording { .. } | RecorderChip::Paused { .. })
}

fn warnings(rv: &RecorderView) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    if rv.mic_quiet {
        out.push((false, tr("Microphone sounded quiet during recording")));
    }
    for note in rv.notes.iter().take(2) {
        if !note.is_empty() {
            out.push((false, note.as_str()));
        }
    }
    if let Some(err) = rv.error.as_deref().filter(|s| !s.is_empty()) {
        out.push((true, err));
    }
    out
}

fn wrap_count_est(s: &str, width: f32, font_px: f32) -> i32 {
    // Factor 0.59 * font_px matches or exceeds Segoe UI Variable + RecordingCanvas width.
    let char_w = font_px * 0.59;
    wrap_plain(s, width, |c| c.chars().count() as f32 * char_w).len().max(1) as i32
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Recording => tr("Recording"),
        Status::Paused => tr("Paused"),
        Status::Transcribing => tr("Transcribing"),
        Status::Done | Status::None => tr("Done"),
        Status::Interrupted => tr("Interrupted"),
        Status::Failed => tr("Error"),
    }
}

pub fn recorder_panel_size(data: &ActionsData) -> (i32, i32) {
    let chip = data.recorder;
    let rv = &data.recorder_view;
    let warns = warnings(rv);
    let warn_h: f32 = warns.iter().map(|(_, w)| wrap_count_est(w, INNER_W, 11.5) as f32 * LINE_H + 4.0).sum();

    let mut h = PAD + HEADER_H + GAP;
    if is_active(chip) {
        h += if rv.system_audio { 38.0 } else { 14.0 };
        h += GAP + if rv.live_lagging { 94.0 } else { 72.0 };
        h += GAP + 44.0 + GAP + FOOTER_H;
    } else {
        let transcribing = matches!(chip, RecorderChip::Transcribing { .. });
        if transcribing {
            // Progress card + compact sources (legend 14+8 + 44px bar).
            h += 76.0 + GAP + 22.0 + 44.0 + GAP;
        } else {
            // Full stacked sources (legend 14+6 + two 48px cards + 6px gap).
            h += 20.0 + 48.0 * 2.0 + 6.0 + GAP;
        }
        h += 44.0;
        if !transcribing {
            let consent = tr("Record only with consent. Headphones recommended for calls.");
            let consent_lines = wrap_count_est(consent, INNER_W, 11.0) as f32;
            let n = rv.recent.len().min(RECENT_CAP);
            let recent_body = if n == 0 { 24.0 } else { n as f32 * 44.0 + (n - 1) as f32 * 4.0 };
            h += 10.0 + consent_lines * LINE_H + GAP + 12.0 + 20.0 + 4.0 + recent_body;
        }
    }
    if !warns.is_empty() {
        h += GAP + warn_h - 4.0;
    }
    h += PAD;
    (WIDTH as i32, h.ceil() as i32)
}

pub fn recorder_panel(ui: &mut Ui<Msg>, data: &ActionsData, r: Rect) {
    let t = ui.theme();
    let chip = data.recorder;
    let border = match chip {
        RecorderChip::Recording { .. } => t.danger.with_alpha(0.35),
        RecorderChip::Paused { .. } => t.warn.with_alpha(0.35),
        _ => t.line,
    };
    ui.fill(r, RADIUS, t.popup_solid);
    ui.stroke(r, RADIUS, 1.0, border);

    let rv = &data.recorder_view;
    let inner = Rect::new(r.x + PAD, r.y + PAD, (r.w - PAD * 2.0).max(0.0), (r.h - PAD * 2.0).max(0.0));
    let mut y = draw_header(ui, chip, rv.system_audio, Rect::new(inner.x, inner.y, inner.w, HEADER_H)) + GAP;

    if is_active(chip) {
        let levels_h = if rv.system_audio { 38.0 } else { 14.0 };
        draw_levels(ui, rv, Rect::new(inner.x, y, inner.w, levels_h));
        y += levels_h + GAP;

        let draft_h = if rv.live_lagging { 94.0 } else { 72.0 };
        draw_draft(ui, rv, Rect::new(inner.x, y, inner.w, draft_h));
        y += draft_h + GAP;

        draw_active_buttons(ui, chip, Rect::new(inner.x, y, inner.w, 44.0));
        y += 44.0 + GAP;

        draw_active_footer(ui, !rv.active_id.is_empty(), Rect::new(inner.x, y, inner.w, FOOTER_H));
        y += FOOTER_H;
    } else {
        let transcribing = matches!(chip, RecorderChip::Transcribing { .. });
        if let RecorderChip::Transcribing { percent } = chip {
            draw_progress(ui, rv, (percent, data.spinner.angle), Rect::new(inner.x, y, inner.w, 76.0));
            y += 76.0 + GAP;
        }
        y = draw_sources(ui, rv.system_audio, transcribing, Rect::new(inner.x, y, inner.w, 0.0));
        y += GAP;
        action_button(
            ui,
            "start",
            Rect::new(inner.x, y, inner.w, 44.0),
            Icon::CircleDot,
            tr("Start recording"),
            true,
            ActionMsg::RecordStart,
        );
        y += 44.0;

        if !transcribing {
            y += 10.0;
            let consent = tr("Record only with consent. Headphones recommended for calls.");
            let style = TextStyle::new(11.0, 400);
            for wrapped in wrap_lines(ui, consent, inner.w, &style) {
                ui.draw_text(
                    &wrapped,
                    Rect::new(inner.x, y, inner.w, LINE_H),
                    &style,
                    t.text_dim,
                    TextOpts { align: TextAlign::Start, ellipsis: true },
                );
                y += LINE_H;
            }
            y += GAP;
            let n = rv.recent.len().min(RECENT_CAP);
            let recent_body = if n == 0 { 24.0 } else { n as f32 * 44.0 + (n - 1) as f32 * 4.0 };
            let recent_h = 12.0 + 20.0 + 4.0 + recent_body;
            draw_recent(ui, &rv.recent, Rect::new(inner.x, y, inner.w, recent_h));
            y += recent_h;
        }
    }

    let warns = warnings(rv);
    if !warns.is_empty() {
        draw_warnings(ui, &warns, inner.x, y + GAP, inner.w);
    }
}

fn draw_header(ui: &mut Ui<Msg>, chip: RecorderChip, system_audio: bool, r: Rect) -> f32 {
    let t = ui.theme();
    let dark = t.kind != ThemeKind::Light;
    let active = is_active(chip);
    let badge = Rect::new(r.x, r.y + (r.h - 32.0) / 2.0, 32.0, 32.0);
    let title = match chip {
        RecorderChip::Recording { .. } => {
            ui.fill(badge, 10.0, t.danger.with_alpha(0.14));
            ui.fill(Rect::new(badge.x + 11.0, badge.y + 11.0, 10.0, 10.0), 5.0, t.danger);
            tr("Recording")
        }
        RecorderChip::Paused { .. } => {
            ui.fill(badge, 10.0, t.warn.with_alpha(0.14));
            lucide::draw(ui, Icon::Pause, badge, 13.0, t.warn);
            tr("Paused")
        }
        _ => {
            ui.fill(badge, 10.0, t.accent_bg);
            lucide::draw(ui, Icon::CircleDot, badge, 17.0, t.icon);
            tr("Recorder")
        }
    };
    let sub = if active {
        tr(if system_audio { "Mic & PC audio" } else { "Mic only" })
    } else {
        tr("Calls & meetings, local transcription")
    };
    let text_x = badge.right() + 10.0;
    let text_w = (r.right() - text_x - if active { 86.0 } else { 0.0 }).max(0.0);
    text(ui, title, Rect::new(text_x, r.y, text_w, 18.0), 14.0, 600, t.text_strong, TextAlign::Start);
    text(ui, sub, Rect::new(text_x, r.y + 19.0, text_w, 15.0), 11.0, 400, t.text_dim, TextAlign::Start);

    if active {
        let timer = chip.text().unwrap_or_default();
        let color = match (chip, dark) {
            (RecorderChip::Paused { .. }, _) => t.warn,
            (_, true) => Color::hex(0xfda4af, 1.0),
            (_, false) => t.danger,
        };
        text(ui, &timer, Rect::new(r.right() - 82.0, r.y, 82.0, r.h), 24.0, 600, color, TextAlign::End);
    }
    r.bottom()
}

fn draw_sources(ui: &mut Ui<Msg>, system_audio: bool, compact: bool, r: Rect) -> f32 {
    let t = ui.theme();
    let dark = t.kind != ThemeKind::Light;
    let legend = tr(if compact { "New recording" } else { "What to record" });
    text(ui, legend, Rect::new(r.x, r.y, r.w, 14.0), 11.0, 400, t.text_dim, TextAlign::Start);

    if compact {
        let box_r = Rect::new(r.x, r.y + 22.0, r.w, 44.0);
        ui.fill(box_r, 12.0, t.fill);
        let seg_w = ((box_r.w - 12.0) / 2.0).max(40.0);
        for (i, (with_pc, label)) in [(true, tr("Mic + PC")), (false, tr("Mic only"))].into_iter().enumerate() {
            let seg = Rect::new(box_r.x + 4.0 + i as f32 * (seg_w + 4.0), box_r.y + 4.0, seg_w, 36.0);
            let selected = system_audio == with_pc;
            ui.with_id(&i, |ui| {
                let id = ui.make_id("src_compact");
                let mut spec = Spec::clickable(Role::Radio, label, Msg::Action(ActionMsg::SetSystemAudio(with_pc)));
                spec.checked = Some(selected);
                let resp = ui.widget(id, seg, spec);
                if selected {
                    ui.fill(seg, 9.0, t.accent.with_alpha(0.20));
                } else if resp.hovered || resp.pressed {
                    ui.fill(seg, 9.0, t.hover);
                }
                if resp.focus_visible {
                    ui.stroke(seg, 9.0, 2.0, t.accent);
                }
                let fg = if selected { t.text_strong } else { t.text_dim };
                text(ui, label, Rect::new(seg.x + 6.0, seg.y, seg.w - 12.0, seg.h), 12.0, 600, fg, TextAlign::Center);
            });
        }
        return box_r.bottom();
    }

    let mut y = r.y + 20.0;
    let cards = [
        (true, tr("Mic & PC audio"), tr("Calls in Telegram, Zoom, Teams")),
        (false, tr("Mic only"), tr("In-room conversation")),
    ];
    for (with_pc, label, desc) in cards {
        let card = Rect::new(r.x, y, r.w, 48.0);
        let selected = system_audio == with_pc;
        ui.with_id(label, |ui| {
            let id = ui.make_id("src_card");
            let mut spec = Spec::clickable(Role::Radio, label, Msg::Action(ActionMsg::SetSystemAudio(with_pc)));
            spec.checked = Some(selected);
            let resp = ui.widget(id, card, spec);
            let idle_bg = if dark { Color::hex(0xffffff, 0.03) } else { t.fill };
            let bg = if selected {
                t.accent.with_alpha(if dark { 0.12 } else { 0.10 })
            } else if resp.hovered || resp.pressed {
                t.fill_hover
            } else {
                idle_bg
            };
            let border = if selected { t.accent_line_strong } else { t.border };
            ui.fill(card, 10.0, bg);
            ui.stroke(card, 10.0, 1.0, border);
            if resp.focus_visible {
                ui.stroke(card.inflate(1.0), 11.0, 2.0, t.accent);
            }

            let dot = Rect::new(card.x + 12.0, card.y + (card.h - 14.0) / 2.0, 14.0, 14.0);
            ui.stroke(dot, 7.0, 1.5, if selected { t.accent } else { t.text_dim });
            if selected {
                ui.fill(dot.inflate(-3.5), 3.5, t.accent);
            }

            let tx = dot.right() + 10.0;
            let tw = (card.right() - tx - 10.0).max(0.0);
            text(ui, label, Rect::new(tx, card.y + 6.0, tw, 17.0), 13.0, 600, t.text_strong, TextAlign::Start);
            text(ui, desc, Rect::new(tx, card.y + 25.0, tw, 15.0), 11.0, 400, t.text_dim, TextAlign::Start);
        });
        y += 54.0;
    }
    y - 6.0
}

fn draw_progress(ui: &mut Ui<Msg>, rv: &RecorderView, (percent, turned): (u8, f32), r: Rect) {
    let t = ui.theme();
    let dark = t.kind != ThemeKind::Light;
    ui.fill(r, 12.0, t.accent.with_alpha(0.08));
    ui.stroke(r, 12.0, 1.0, t.accent_line);
    let inner = Rect::new(r.x + 12.0, r.y + 10.0, (r.w - 24.0).max(0.0), (r.h - 20.0).max(0.0));

    let heading = match rv.transcribing.as_ref().map(|item| item.title.as_str()).filter(|s| !s.is_empty()) {
        Some(title) => tr_args("Transcribing \"{title}\"", &[("title", title)]),
        None => tr("Transcribing…").into(),
    };
    let pct_text = format!("{percent} %");
    let pct_color = if dark { Color::hex(0xc7d2fe, 1.0) } else { t.accent };
    let pct_w = 40.0;

    lucide::spinner(ui, turned, Rect::new(inner.x, inner.y + 2.0, 14.0, 14.0), 14.0, t.icon);
    text(
        ui,
        &heading,
        Rect::new(inner.x + 22.0, inner.y, (inner.w - 26.0 - pct_w).max(0.0), 18.0),
        13.0,
        600,
        t.text_strong,
        TextAlign::Start,
    );
    text(ui, &pct_text, Rect::new(inner.right() - pct_w, inner.y, pct_w, 18.0), 12.0, 600, pct_color, TextAlign::End);

    let bar = Rect::new(inner.x, inner.y + 26.0, inner.w, 6.0);
    ui.fill(bar, 3.0, t.track);
    let fill_w = bar.w * (f32::from(percent) / 100.0).clamp(0.0, 1.0);
    if fill_w > 0.5 {
        ui.fill(Rect::new(bar.x, bar.y, fill_w, bar.h), 3.0, t.accent);
    }

    let has_open = rv.transcribing.as_ref().is_some_and(|item| !item.id.is_empty());
    let open_w = if has_open { (ui.measure(tr("Open"), &TextStyle::new(12.0, 400)).x + 10.0).max(40.0) } else { 0.0 };
    let foot_y = bar.bottom() + 6.0;
    text(
        ui,
        tr("You will be notified when ready"),
        Rect::new(inner.x, foot_y, (inner.w - open_w - 6.0).max(0.0), 18.0),
        11.0,
        400,
        t.text_dim,
        TextAlign::Start,
    );
    if has_open {
        let open_r = Rect::new(inner.right() - open_w, foot_y, open_w, 18.0);
        if button(ui, "open_transcribing", open_r, tr("Open"), Msg::Action(ActionMsg::OpenTranscribingRecording)) {
            ui.fill(open_r, 5.0, t.hover);
        }
        text(ui, tr("Open"), open_r, 12.0, 400, t.icon, TextAlign::Center);
    }
}

fn draw_levels(ui: &mut Ui<Msg>, rv: &RecorderView, r: Rect) {
    let t = ui.theme();
    let dark = t.kind != ThemeKind::Light;
    let mic_fg = if dark { Color::hex(0x7dd3fc, 1.0) } else { t.info };
    level_bar(ui, tr("Me"), rv.mic_level, mic_fg, Color::hex(0x38bdf8, 1.0), Rect::new(r.x, r.y, r.w, 14.0));
    if rv.system_audio {
        level_bar(
            ui,
            tr("PC"),
            rv.system_level,
            t.warn,
            Color::hex(0xf59e0b, 1.0),
            Rect::new(r.x, r.y + 24.0, r.w, 14.0),
        );
    }
}

fn level_bar(ui: &mut Ui<Msg>, label: &str, level: f32, label_fg: Color, bar_fill: Color, r: Rect) {
    let t = ui.theme();
    text(ui, label, Rect::new(r.x, r.y, 26.0, r.h), 11.0, 600, label_fg, TextAlign::Start);
    let track = Rect::new(r.x + 36.0, r.y + (r.h - 6.0) / 2.0, (r.w - 36.0).max(10.0), 6.0);
    ui.fill(track, 3.0, t.track);
    let fill_w = track.w * (level * 3.0).clamp(0.0, 1.0);
    if fill_w > 0.5 {
        ui.fill(Rect::new(track.x, track.y, fill_w, track.h), 3.0, bar_fill);
    }
}

fn draw_draft(ui: &mut Ui<Msg>, rv: &RecorderView, r: Rect) {
    let t = ui.theme();
    let dark = t.kind != ThemeKind::Light;
    ui.fill(r, 12.0, if dark { Color::hex(0xffffff, 0.04) } else { t.fill });
    let pad = Rect::new(r.x + 12.0, r.y + 10.0, (r.w - 24.0).max(0.0), 14.0);
    text(ui, tr("Draft"), pad, 10.0, 600, t.text_dim, TextAlign::Start);
    let line_fg = if dark { Color::hex(0xc4c8dc, 1.0) } else { t.text };
    if rv.draft_lines.is_empty() {
        text(
            ui,
            tr("Text will appear as you talk"),
            Rect::new(pad.x, pad.bottom() + 6.0, pad.w, 17.0),
            12.0,
            400,
            t.text_dim,
            TextAlign::Start,
        );
    } else {
        for (i, line) in rv.draft_lines.iter().take(2).enumerate() {
            text(
                ui,
                line,
                Rect::new(pad.x, pad.bottom() + 6.0 + i as f32 * 18.0, pad.w, 17.0),
                12.0,
                400,
                line_fg,
                TextAlign::Start,
            );
        }
    }
    if rv.live_lagging {
        text(
            ui,
            tr("Draft is falling behind — full text after stop"),
            Rect::new(pad.x, r.bottom() - 22.0, pad.w, 16.0),
            11.0,
            400,
            t.warn,
            TextAlign::Start,
        );
    }
}

fn draw_active_buttons(ui: &mut Ui<Msg>, chip: RecorderChip, r: Rect) {
    let col_w = ((r.w - 8.0) / 2.0).max(40.0);
    let paused = matches!(chip, RecorderChip::Paused { .. });
    action_button(
        ui,
        "pause",
        Rect::new(r.x, r.y, col_w, r.h),
        if paused { Icon::Play } else { Icon::Pause },
        tr(if paused { "Resume" } else { "Pause" }),
        false,
        ActionMsg::RecordPause,
    );
    action_button(
        ui,
        "stop",
        Rect::new(r.x + col_w + 8.0, r.y, col_w, r.h),
        Icon::Square,
        tr("Stop"),
        true,
        ActionMsg::RecordStop,
    );
}

fn action_button(ui: &mut Ui<Msg>, key: &str, r: Rect, icon: Icon, label: &str, primary: bool, action: ActionMsg) {
    ui.with_id(key, |ui| {
        let t = ui.theme();
        let hovered = button(ui, "btn", r, label, Msg::Action(action));
        if primary {
            ui.fill(r, 12.0, Color::hex(if hovered { BTN_PRIMARY_HOVER } else { BTN_PRIMARY }, 1.0));
        } else {
            ui.fill(r, 12.0, if hovered { t.fill_hover } else { t.fill });
            ui.stroke(r, 12.0, 1.0, t.hover);
        }
        let fg = if primary { Color::hex(0xffffff, 1.0) } else { t.text };
        let style = TextStyle::new(if primary { 14.0 } else { 13.0 }, 600);
        let text_w = ui.measure(label, &style).x.min((r.w - 30.0).max(16.0));
        let total = 13.0 + 8.0 + text_w;
        let sx = r.x + (r.w - total) / 2.0;
        let icon_r = Rect::new(sx, r.y + (r.h - 13.0) / 2.0, 13.0, 13.0);
        if matches!(icon, Icon::CircleDot) && primary {
            ui.fill(Rect::new(sx, r.y + (r.h - 12.0) / 2.0, 12.0, 12.0), 6.0, fg);
        } else if matches!(icon, Icon::Square) && primary {
            ui.fill(Rect::new(sx, r.y + (r.h - 11.0) / 2.0, 11.0, 11.0), 2.0, fg);
        } else {
            lucide::draw(ui, icon, icon_r, 13.0, fg);
        }
        ui.draw_text(
            label,
            Rect::new(sx + 21.0, r.y, text_w + 2.0, r.h),
            &style,
            fg,
            TextOpts { align: TextAlign::Start, ellipsis: true },
        );
    });
}

fn draw_active_footer(ui: &mut Ui<Msg>, has_id: bool, r: Rect) {
    let t = ui.theme();
    let label = tr("Open in chat");
    let link_w = (ui.measure(label, &TextStyle::new(12.0, 400)).x + 22.0).max(88.0);
    let style = TextStyle::new(11.0, 400);
    let note = tr("Echo replies are muted while recording");
    let lines = wrap_lines(ui, note, (r.w - link_w - 8.0).max(40.0), &style);
    let top = r.y + (r.h - LINE_H * lines.len().min(2) as f32) / 2.0;
    for (i, line) in lines.iter().take(2).enumerate() {
        let row = Rect::new(r.x, top + i as f32 * LINE_H, (r.w - link_w - 8.0).max(0.0), LINE_H);
        ui.draw_text(line, row, &style, t.text_dim, TextOpts { align: TextAlign::Start, ellipsis: true });
    }
    if has_id {
        let link_r = Rect::new(r.right() - link_w, r.y + (r.h - 22.0) / 2.0, link_w, 22.0);
        if button(ui, "open_in_chat", link_r, label, Msg::Action(ActionMsg::OpenActiveRecording)) {
            ui.fill(link_r, 6.0, t.hover);
        }
        text(
            ui,
            label,
            Rect::new(link_r.x + 2.0, link_r.y, (link_r.w - 18.0).max(0.0), link_r.h),
            12.0,
            400,
            t.icon,
            TextAlign::Start,
        );
        lucide::draw(
            ui,
            Icon::ArrowUpRight,
            Rect::new(link_r.right() - 14.0, link_r.y + 5.0, 12.0, 12.0),
            12.0,
            t.icon,
        );
    }
}

fn draw_recent(ui: &mut Ui<Msg>, items: &[RecentRecordingView], r: Rect) {
    let t = ui.theme();
    ui.fill(Rect::new(r.x, r.y, r.w, 1.0), 0.0, t.line);
    let head_y = r.y + 12.0;
    let all_w = (ui.measure(tr("All"), &TextStyle::new(12.0, 400)).x + 12.0).max(32.0);
    text(
        ui,
        tr("Recent recordings"),
        Rect::new(r.x, head_y, (r.w - all_w - 8.0).max(0.0), 20.0),
        11.0,
        400,
        t.text_dim,
        TextAlign::Start,
    );
    let all_r = Rect::new(r.right() - all_w, head_y, all_w, 20.0);
    if button(ui, "recordings", all_r, tr("All"), Msg::Action(ActionMsg::Recordings)) {
        ui.fill(all_r, 6.0, t.hover);
    }
    text(ui, tr("All"), all_r, 12.0, 400, t.icon, TextAlign::Center);

    let mut y = head_y + 24.0;
    if items.is_empty() {
        text(ui, tr("No recordings yet"), Rect::new(r.x, y, r.w, 24.0), 12.0, 400, t.text_dim, TextAlign::Center);
        return;
    }
    for (i, item) in items.iter().take(RECENT_CAP).enumerate() {
        draw_recent_item(ui, i, item, Rect::new(r.x, y, r.w, 44.0));
        y += 48.0;
    }
}

fn draw_recent_item(ui: &mut Ui<Msg>, index: usize, item: &RecentRecordingView, r: Rect) {
    ui.with_id(&index, |ui| {
        let t = ui.theme();
        if button(ui, "recent", r, &item.title, Msg::Action(ActionMsg::OpenRecent(index))) {
            ui.fill(r, 10.0, t.fill);
        }
        lucide::draw(
            ui,
            Icon::MessageSquare,
            Rect::new(r.x + 8.0, r.y + (r.h - 15.0) / 2.0, 15.0, 15.0),
            15.0,
            t.text_dim,
        );
        let tw = (r.w - 40.0).max(0.0);
        text(ui, &item.title, Rect::new(r.x + 33.0, r.y + 5.0, tw, 18.0), 13.0, 400, t.text_strong, TextAlign::Start);
        let meta = format!("{} · {}", item.duration, status_label(item.status).to_lowercase());
        text(ui, &meta, Rect::new(r.x + 33.0, r.y + 24.0, tw, 15.0), 11.0, 400, t.text_dim, TextAlign::Start);
    });
}

fn draw_warnings(ui: &mut Ui<Msg>, list: &[(bool, &str)], x: f32, mut y: f32, w: f32) {
    let t = ui.theme();
    let style = TextStyle::new(11.5, 400);
    for &(is_err, msg) in list {
        let color = if is_err { t.danger } else { t.warn };
        for wrapped in wrap_lines(ui, msg, w, &style) {
            ui.draw_text(
                &wrapped,
                Rect::new(x, y, w, LINE_H),
                &style,
                color,
                TextOpts { align: TextAlign::Start, ellipsis: true },
            );
            y += LINE_H;
        }
        y += 4.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::actions_view::TranscribingView;
    use echo_ui::{DrawOp, Input, Point, RecordingCanvas, Session, Theme};

    fn recent(n: usize) -> Vec<RecentRecordingView> {
        (0..n)
            .map(|i| RecentRecordingView {
                id: format!("20260101-12000{i}-abcd"),
                title: format!("Conversation {i}"),
                duration: "03:15".into(),
                status: match i % 4 {
                    0 => Status::Done,
                    1 => Status::Interrupted,
                    2 => Status::Failed,
                    _ => Status::Transcribing,
                },
            })
            .collect()
    }

    fn run(data: &ActionsData, theme: &Theme) -> (echo_ui::Frame<Msg>, Vec<DrawOp>, f32) {
        let (w, h) = recorder_panel_size(data);
        let area = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::<Msg>::new();
        session.paint(&mut canvas, theme, 1.0, &Input::default(), &[], area, |ui| {
            recorder_panel(ui, data, area);
        });
        (session.frame().clone(), canvas.ops, h as f32)
    }

    fn texts(ops: &[DrawOp]) -> Vec<(String, f32)> {
        ops.iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, rect, .. } => Some((text.clone(), rect.bottom())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn fits_content_across_all_states() {
        let long_note = "Saved microphone is not connected — using Windows default";
        let chips = [
            RecorderChip::Idle,
            RecorderChip::Recording { secs: 754 },
            RecorderChip::Paused { secs: 125 },
            RecorderChip::Transcribing { percent: 40 },
            RecorderChip::Done,
        ];
        for count in [0, 3] {
            for sys in [false, true] {
                for chip in chips {
                    let mut data = ActionsData { recorder: chip, ..ActionsData::default() };
                    data.recorder_view = RecorderView {
                        active_id: "20260101-120000-0001".into(),
                        transcribing: matches!(chip, RecorderChip::Transcribing { .. }).then(|| TranscribingView {
                            id: "20260101-120000-0002".into(),
                            title: "Standup".into(),
                            percent: 40,
                        }),
                        recent: recent(count),
                        notes: vec![long_note.into()],
                        draft_lines: vec!["Me: hello".into(), "Speaker: hi there".into()],
                        live_lagging: true,
                        mic_quiet: true,
                        system_audio: sys,
                        mic_level: 0.4,
                        system_level: 0.2,
                        error: Some("Failed to capture PC audio".into()),
                    };
                    let (_, ops, h) = run(&data, &Theme::dark());
                    let drawn = texts(&ops);
                    assert!(drawn.iter().all(|(_, bottom)| *bottom <= h), "{chip:?} {count} {sys}: {drawn:?} over {h}");
                }
            }
        }
    }

    #[test]
    fn idle_and_transcribing_match_old_echo_states() {
        let mut idle = ActionsData { recorder: RecorderChip::Idle, ..ActionsData::default() };
        idle.recorder_view.recent = recent(4);
        let (_, ops, _) = run(&idle, &Theme::light());
        let list: Vec<String> = texts(&ops).into_iter().map(|(s, _)| s).collect();
        assert!(list.iter().any(|t| t == "What to record"));
        assert!(list.iter().any(|t| t == "Mic & PC audio"));
        assert!(list.iter().any(|t| t == "Mic only"));
        assert!(list.iter().any(|t| t == "Start recording"));
        assert!(list.iter().any(|t| t == "Recent recordings"));
        assert!(list.iter().any(|t| t == "Conversation 2"));
        assert!(!list.iter().any(|t| t == "Conversation 3"));
        assert!(!list.iter().any(|t| t == "Open in chat"));

        let mut busy = ActionsData { recorder: RecorderChip::Transcribing { percent: 40 }, ..ActionsData::default() };
        busy.recorder_view.transcribing =
            Some(TranscribingView { id: "id2".into(), title: "Standup".into(), percent: 40 });
        let (_, ops, _) = run(&busy, &Theme::dark());
        let list: Vec<String> = texts(&ops).into_iter().map(|(s, _)| s).collect();
        assert!(list.iter().any(|t| t == "New recording"));
        assert!(list.iter().any(|t| t == "Mic + PC"));
        assert!(list.iter().any(|t| t == "Transcribing \"Standup\""));
        assert!(list.iter().any(|t| t == "40 %"));
        assert!(list.iter().any(|t| t == "Open"));
        assert!(list.iter().any(|t| t == "Start recording"));
        assert!(!list.iter().any(|t| t == "Recent recordings"));
    }

    #[test]
    fn active_and_clicks_work() {
        let mut idle = ActionsData { recorder: RecorderChip::Idle, ..ActionsData::default() };
        idle.recorder_view.recent = recent(2);
        let (frame, _, _) = run(&idle, &Theme::dark());
        let hit_action = |f: &echo_ui::Frame<Msg>, name: &str| -> Option<Msg> {
            let h = f.hits.iter().find(|h| h.name == name)?;
            f.hit_test(Point::new(h.rect.x + h.rect.w / 2.0, h.rect.y + h.rect.h / 2.0)).and_then(|x| x.action.clone())
        };
        assert_eq!(hit_action(&frame, "All"), Some(Msg::Action(ActionMsg::Recordings)));
        assert_eq!(hit_action(&frame, "Mic only"), Some(Msg::Action(ActionMsg::SetSystemAudio(false))));
        assert_eq!(hit_action(&frame, "Mic & PC audio"), Some(Msg::Action(ActionMsg::SetSystemAudio(true))));
        assert_eq!(hit_action(&frame, "Start recording"), Some(Msg::Action(ActionMsg::RecordStart)));
        assert_eq!(hit_action(&frame, "Conversation 1"), Some(Msg::Action(ActionMsg::OpenRecent(1))));

        let mut active = ActionsData { recorder: RecorderChip::Recording { secs: 754 }, ..ActionsData::default() };
        active.recorder_view = RecorderView {
            active_id: "20260101-120000-0001".into(),
            system_audio: true,
            draft_lines: vec!["Me: let us start".into()],
            ..RecorderView::default()
        };
        let (af, ops, _) = run(&active, &Theme::dark());
        let list: Vec<String> = texts(&ops).into_iter().map(|(s, _)| s).collect();
        assert!(list.iter().any(|t| t == "Recording"));
        assert!(list.iter().any(|t| t == "12:34"));
        assert!(list.iter().any(|t| t == "Me"));
        assert!(list.iter().any(|t| t == "PC"));
        assert!(list.iter().any(|t| t == "Draft"));
        assert!(!list.iter().any(|t| t == "Start recording"));
        assert_eq!(hit_action(&af, "Pause"), Some(Msg::Action(ActionMsg::RecordPause)));
        assert_eq!(hit_action(&af, "Stop"), Some(Msg::Action(ActionMsg::RecordStop)));
        assert_eq!(hit_action(&af, "Open in chat"), Some(Msg::Action(ActionMsg::OpenActiveRecording)));
    }
}
