//! The player popup: cover, track, a progress line that can be dragged, and transport.

use echo_core::bar_actions::{track_time, MediaCommand};
use echo_core::i18n::tr;
use echo_ui::{Rect, Role, TextAlign, Ui};

use super::super::actions_view::{seek_line, ActionMsg, MusicView};
use super::{ghost, lucide, text, BarData, Icon, Msg};

pub const SIZE: (i32, i32) = (320, 172);
const PAD: f32 = 16.0;

pub fn music_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let inner = Rect::new(r.x + PAD, r.y + PAD, r.w - 2.0 * PAD, r.h - 2.0 * PAD);
    let Some(m) = &data.actions.music else {
        let id = ui.make_id("idle");
        let line = tr("Nothing is playing");
        ui.a11y_text(id, Role::Text, line, inner);
        text(ui, line, inner, 13.0, 400, t.text_dim, TextAlign::Center);
        return;
    };
    head(ui, m, Rect::new(inner.x, inner.y, inner.w, 56.0));

    let line = Rect::new(inner.x, inner.y + 66.0, inner.w, 16.0);
    let done = m.progress.unwrap_or(0.0).clamp(0.0, 1.0);
    if m.progress.is_some() && m.duration_ms > 0 {
        let track = Rect::new(line.x, line.center().y - 2.0, line.w, 4.0);
        ui.fill(track, 2.0, t.border);
        ui.fill(Rect::new(track.x, track.y, track.w * done, track.h), 2.0, t.accent);
        if m.can_seek {
            ui.fill(Rect::new(track.x + track.w * done - 5.0, track.y - 3.0, 10.0, 10.0), 5.0, t.accent);
            seek_line(ui, line, done, m.duration_ms);
        } else {
            let id = ui.make_id("progress");
            let value = track_time((done * m.duration_ms as f32).round() as u64);
            ui.a11y_value(id, Role::ProgressBar, tr("Playback position"), Some(value), None, line);
        }
        let times = Rect::new(line.x, line.bottom(), line.w, 14.0);
        let at = track_time((done * m.duration_ms as f32).round() as u64);
        text(ui, &at, times, 11.0, 400, t.text_dim, TextAlign::Start);
        text(ui, &track_time(m.duration_ms), times, 11.0, 400, t.text_dim, TextAlign::End);
    }

    let toggle = if m.playing { (Icon::Pause, tr("Pause")) } else { (Icon::Play, tr("Play")) };
    let buttons = [
        ("prev", (Icon::SkipBack, tr("Previous track")), MediaCommand::Previous, m.can_prev),
        ("play", toggle, MediaCommand::PlayPause, m.can_play_pause),
        ("next", (Icon::SkipForward, tr("Next track")), MediaCommand::Next, m.can_next),
    ];
    let x = inner.center().x - 66.0;
    for (i, (key, (icon, name), command, on)) in buttons.into_iter().enumerate() {
        let at = Rect::new(x + i as f32 * 48.0, inner.bottom() - 36.0, 36.0, 36.0);
        if on {
            ghost(ui, key, at, name, Msg::Action(ActionMsg::Media(command)));
        }
        lucide::draw(ui, icon, at, 18.0, if on { t.text } else { t.text_faint });
    }
}

/// Cover and titles; a click shows the player's window.
fn head(ui: &mut Ui<Msg>, m: &MusicView, r: Rect) {
    let t = ui.theme();
    let name = format!("{}, {}. {}", m.title, m.artist, tr("Show player window"));
    ghost(ui, "player", r, &name, Msg::Action(ActionMsg::ActivatePlayer));
    let cover = Rect::new(r.x, r.y, 56.0, 56.0);
    match m.cover {
        Some(id) => ui.clip(cover, 8.0, |ui| ui.image(id, cover)),
        None => {
            ui.fill(cover, 8.0, t.accent_bg);
            ui.glyph('\u{E8D6}', cover, t.icon);
        }
    }
    let x = cover.right() + 12.0;
    let w = r.right() - x;
    text(ui, &m.title, Rect::new(x, r.y + 8.0, w, 20.0), 14.0, 600, t.text, TextAlign::Start);
    text(ui, &m.artist, Rect::new(x, r.y + 30.0, w, 18.0), 12.0, 400, t.text_dim, TextAlign::Start);
}
