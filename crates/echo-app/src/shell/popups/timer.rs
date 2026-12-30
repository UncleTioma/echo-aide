//! Pomodoro (or plain countdown) popup of the timer widget.

use echo_core::{bar_actions, commands::timers::Phase, i18n::tr, textbox::TextBox};
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextStyle, Ui};

use super::{button, check_box, custom_secs, field, ghost, lucide, text, ActionMsg, BarData, Icon, Msg};

const WIDTH: i32 = 300;
const COUNTDOWNS: [u32; 5] = [1, 5, 10, 15, 30];
/// Running timers listed under the field.
const ROWS: usize = 3;

fn plain(data: &BarData) -> bool {
    data.layout.entries.iter().any(|e| e.id == "timer" && e.variant == "timer")
}

fn running(data: &BarData) -> usize {
    usize::from(data.actions.timer.pomodoro.is_some()) + data.actions.timer.timers.len()
}

pub fn size(data: &BarData) -> (i32, i32) {
    let base = if plain(data) { 188 } else { 272 };
    let rows = running(data).min(ROWS) as i32;
    (WIDTH, if rows > 0 { base + 14 + rows * 26 } else { base })
}

pub fn timer_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut tb = data.timer_custom.clone();
    paint_timer(ui, data, &mut tb, r);
}

pub fn timer_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) {
    let mut tb = std::mem::take(&mut data.timer_custom);
    paint_timer(ui, data, &mut tb, r);
    data.timer_custom = tb;
}

fn paint_timer(ui: &mut Ui<Msg>, data: &BarData, tb: &mut TextBox, r: Rect) {
    let inner = Rect::new(r.x + 18.0, r.y + 18.0, r.w - 36.0, r.h - 36.0);
    let y = if plain(data) { countdowns(ui, inner) } else { pomodoro(ui, data, inner) };
    custom(ui, tb, Rect::new(inner.x, y, inner.w, 34.0));
    active(ui, data, Rect::new(inner.x, y + 34.0, inner.w, 0.0));
}

fn countdowns(ui: &mut Ui<Msg>, inner: Rect) -> f32 {
    let t = ui.theme();
    text(ui, tr("Timer"), Rect::new(inner.x, inner.y, inner.w, 22.0), 15.0, 600, t.text, TextAlign::Start);
    let width = (inner.w - 12.0) / 3.0;
    for (i, minutes) in COUNTDOWNS.into_iter().enumerate() {
        let (col, row) = ((i % 3) as f32, (i / 3) as f32);
        let r = Rect::new(inner.x + col * (width + 6.0), inner.y + 32.0 + row * 43.0, width, 37.0);
        let label = format!("{minutes} {}", tr("min"));
        ui.with_id(&minutes, |ui| {
            let hovered = button(ui, "cd", r, &label, Msg::Action(ActionMsg::Countdown(minutes)));
            ui.fill(r, 10.0, if hovered { t.fill_hover } else { t.fill });
            text(ui, &label, r, 13.0, 600, t.text, TextAlign::Center);
        });
    }
    inner.y + 126.0
}

fn pomodoro(ui: &mut Ui<Msg>, data: &BarData, inner: Rect) -> f32 {
    header(ui, data, Rect::new(inner.x, inner.y, inner.w, 22.0));
    let t = ui.theme();
    let v = &data.actions.timer;
    let current = v.pomodoro.map_or(Phase::Work, |p| p.phase);
    let mut y = inner.y + 32.0;
    let presets = [(Phase::Work, 25, 39.0), (Phase::ShortBreak, 5, 37.0), (Phase::LongBreak, 15, 37.0)];
    for (i, (phase, minutes, h)) in presets.into_iter().enumerate() {
        let row = Rect::new(inner.x, y, inner.w, h);
        let primary = current == phase;
        let tomato = if phase == Phase::Work { "🍅 " } else { "" };
        let name = format!("{tomato}{}", bar_actions::phase_label(phase));
        ui.with_id(&i, |ui| {
            let id = ui.make_id("preset");
            let spec = Spec::clickable(Role::Button, &name, Msg::Action(ActionMsg::PhaseStart(phase)));
            let resp = ui.widget(id, row, spec);
            let hovered = resp.hovered || resp.pressed;
            ui.fill(
                row,
                10.0,
                if primary {
                    t.accent_bg
                } else if hovered {
                    t.fill_hover
                } else {
                    t.fill
                },
            );
            if primary || resp.focus_visible {
                ui.stroke(row, 10.0, 1.0, t.accent_line);
            }
            let pad = Rect::new(row.x + 18.0, row.y, row.w - 36.0, row.h);
            text(ui, &name, pad, 13.0, 400, t.text, TextAlign::Start);
            let ink = if primary { t.text } else { t.text_dim };
            text(ui, &format!("{minutes} {}", tr("min")), pad, 13.0, 600, ink, TextAlign::End);
        });
        y += h + 6.0;
    }

    let controls = Rect::new(inner.x, y + 4.0, inner.w, 23.0);
    check_box(
        ui,
        Rect::new(controls.x, controls.y, 140.0, controls.h),
        tr("Auto-cycle"),
        v.auto_advance,
        Msg::Action(ActionMsg::AutoAdvance),
        t.text_dim,
    );
    let label = tr("Next phase");
    let width = (ui.measure(label, &TextStyle::new(12.0, 400)).x + 34.0).min(150.0);
    let skip = Rect::new(controls.right() - width, controls.y, width, controls.h);
    let hovered = ghost(ui, "skip", skip, label, Msg::Action(ActionMsg::PomodoroSkip));
    let ink = if hovered { t.text } else { t.text_dim };
    lucide::draw(ui, Icon::SkipForward, Rect::new(skip.x + 8.0, skip.y + 4.0, 14.0, 14.0), 14.0, ink);
    text(ui, label, Rect::new(skip.x + 26.0, skip.y, width - 26.0, skip.h), 12.0, 400, ink, TextAlign::Start);
    controls.bottom() + 11.0
}

/// Title, cycle dots, counter and the reset button.
fn header(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let v = &data.actions.timer;
    text(ui, tr("Pomodoro"), r, 15.0, 600, t.text, TextAlign::Start);
    let resettable = v.completed > 0 || v.pomodoro.is_some_and(|p| p.phase != Phase::Work);
    let mut right = r.right();
    if resettable {
        let reset = Rect::new(right - 22.0, r.y, 22.0, 22.0);
        let hovered = ghost(ui, "reset", reset, tr("Reset cycle"), Msg::Action(ActionMsg::PomodoroStop));
        lucide::draw(ui, Icon::RotateCcw, reset, 12.0, if hovered { t.text } else { t.text_dim });
        right -= 28.0;
    }
    let count = v.completed.to_string();
    let count_w = ui.measure(&count, &TextStyle::new(12.0, 400)).x.max(7.0);
    text(ui, &count, Rect::new(right - count_w, r.y, count_w, r.h), 12.0, 400, t.text_dim, TextAlign::End);
    let dots = v.long_break_every.clamp(1, 8);
    let step = bar_actions::cycle_step(v.completed, v.long_break_every);
    let start = right - count_w - 6.0 - (dots as f32 * 11.0 - 4.0);
    for i in 0..dots {
        let dot = Rect::new(start + i as f32 * 11.0, r.y + (r.h - 7.0) / 2.0, 7.0, 7.0);
        ui.fill(dot, 3.5, if i < step { t.accent } else { t.track });
    }
}

/// "Custom min" and Start.
fn custom(ui: &mut Ui<Msg>, tb: &mut TextBox, r: Rect) {
    let t = ui.theme();
    // The button is 48 wide in English and grows with longer words.
    let width = (ui.measure(tr("Start"), &TextStyle::new(12.0, 400)).x + 22.0).max(48.0);
    let input = Rect::new(r.x, r.y, r.w - width - 7.0, r.h);
    ui.fill(input, 10.0, Color::rgba(0.0, 0.0, 0.0, if t.kind == echo_ui::ThemeKind::Light { 0.0 } else { 0.25 }));
    ui.stroke(input, 10.0, 1.0, t.line);
    let inner = Rect::new(input.x + 10.0, input.y, input.w - 20.0, input.h);
    field(ui, inner, tr("Custom min"), tb, tr("Custom min"), TextStyle::new(13.0, 400));
    let start = Rect::new(input.right() + 7.0, r.y, width, r.h);
    let secs = custom_secs(tb.text());
    ui.disabled(secs.is_none(), |ui| {
        let action = Msg::Action(ActionMsg::CustomTimer(secs.unwrap_or(60)));
        let hovered = button(ui, "start", start, tr("Start"), action);
        let fill = match secs {
            None => t.fill,
            Some(_) if hovered => t.accent_line,
            Some(_) => t.accent_bg,
        };
        ui.fill(start, 10.0, fill);
        let ink = if secs.is_some() { t.text } else { t.text_faint };
        text(ui, tr("Start"), start, 12.0, 400, ink, TextAlign::Center);
    });
}

/// Running countdowns with their cancel buttons.
fn active(ui: &mut Ui<Msg>, data: &BarData, at: Rect) {
    if running(data) == 0 {
        return;
    }
    let t = ui.theme();
    let v = &data.actions.timer;
    let phase =
        v.pomodoro.map(|p| (bar_actions::phase_label(p.phase), v.pomodoro_time.as_str(), ActionMsg::PomodoroStop));
    let timers = v.timers.iter().enumerate().map(|(i, (name, left))| {
        let name = if name.is_empty() { tr("Timer") } else { name.as_str() };
        (name, left.as_str(), ActionMsg::CancelTimer(i))
    });
    ui.fill(Rect::new(at.x, at.y + 10.0, at.w, 1.0), 0.0, t.line);
    for (i, (name, left, cancel)) in phase.into_iter().chain(timers).take(ROWS).enumerate() {
        let line = Rect::new(at.x, at.y + 16.0 + i as f32 * 26.0, at.w, 24.0);
        ui.with_id(&("running", i), |ui| {
            text(ui, name, Rect::new(line.x, line.y, line.w - 92.0, line.h), 13.0, 400, t.text, TextAlign::Start);
            text(ui, left, Rect::new(line.right() - 88.0, line.y, 58.0, line.h), 13.0, 600, t.text, TextAlign::End);
            let x = Rect::new(line.right() - 22.0, line.y + 1.0, 22.0, 22.0);
            let hovered = ghost(ui, "cancel", x, tr("Cancel"), Msg::Action(cancel));
            lucide::draw(ui, Icon::X, x, 14.0, if hovered { t.danger } else { t.text_dim });
        });
    }
}
