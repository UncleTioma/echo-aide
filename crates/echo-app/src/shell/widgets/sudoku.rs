use crate::shell::canvas::PainterCanvas;
use echo_core::i18n::tr;
use echo_core::paths::sudoku_path;
use echo_core::widgets::sudoku::{parse_char_key, Difficulty, SudokuKey, SudokuState};
use echo_platform::bar_metrics::random_bytes;
use echo_ui::{
    Color, Event, Input, Key, Point, Rect, Response, Role, Session, Spec, TextAlign, TextOpts, TextStyle, Theme,
    ThemeKind, Ui, WidgetId,
};
use std::path::Path;

#[derive(Default)]
pub struct SudokuOutcome {
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Difficulty(Difficulty),
    TogglePause,
    NewGame,
    SelectCell(usize),
    ToggleNotes,
    Hint,
    Clear,
    Digit(u8),
}

pub fn random_seed() -> u64 {
    let seed = random_bytes::<8>().map(u64::from_le_bytes).unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64)
    });
    seed.max(1)
}

pub fn load(dir: &Path) -> SudokuState {
    let path = sudoku_path(dir);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Some(state) = SudokuState::from_json(&raw) {
            return state;
        }
    }
    SudokuState::new(Difficulty::Medium, random_seed())
}

pub fn save(dir: &Path, state: &SudokuState) {
    if let Ok(json) = state.to_json() {
        let _ = std::fs::write(sudoku_path(dir), json);
    }
}

pub fn sample() -> SudokuState {
    let mut s = SudokuState::new(Difficulty::Medium, 20_261_226);
    s.seconds = 1;
    let pick = (0..81).find(|&i| !s.grid[i].fixed).unwrap_or(0);
    s.select(pick);
    s
}

struct Colors {
    surface0: Color,
    surface1: Color,
    border: Color,
    ink1: Color,
    ink2: Color,
    ink4: Color,
    ink5: Color,
    magenta: Color,
    peer_bg: Color,
    user_digit: Color,
    conflict_bg: Color,
    conflict_fg: Color,
    white: Color,
}

impl Colors {
    fn of(t: &Theme) -> Self {
        let dark = t.kind != ThemeKind::Light;
        let tint = if dark {
            Color::hex(0xffffff, 1.0)
        } else {
            Color::hex(0x18181b, 1.0)
        };
        Self {
            surface0: if dark { Color::hex(0x121214, 1.0) } else { t.bar_bg },
            surface1: if dark { Color::hex(0x19191b, 1.0) } else { t.card },
            border: tint.with_alpha(0.12),
            ink1: if dark { Color::hex(0xf5f5f5, 1.0) } else { t.text_strong },
            ink2: if dark { Color::hex(0xe5e5e5, 1.0) } else { t.text },
            ink4: if dark { Color::hex(0xa3a3a3, 1.0) } else { t.text_dim },
            ink5: if dark { Color::hex(0x737373, 1.0) } else { t.text_faint },
            magenta: Color::hex(0xdb2777, 1.0),
            peer_bg: tint.with_alpha(0.06),
            user_digit: if dark { Color::hex(0xf472b6, 1.0) } else { Color::hex(0xbe185d, 1.0) },
            conflict_bg: Color::hex(0xf43f5e, 0.22),
            conflict_fg: Color::hex(0xfb7185, 1.0),
            white: Color::hex(0xffffff, 1.0),
        }
    }
}

fn text_style(size: f32, weight: u16, mono: bool) -> TextStyle {
    TextStyle { size, weight, mono }
}

fn draw_centered<M: Clone>(ui: &mut Ui<'_, M>, s: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(
        s,
        rect,
        &style,
        color,
        TextOpts {
            align: TextAlign::Center,
            ellipsis: true,
        },
    );
}

fn apply_keyboard<M: Clone>(ui: &Ui<'_, M>, board_id: WidgetId, state: &mut SudokuState) -> bool {
    let mut changed = false;
    let has_text = !ui.input().text.is_empty();
    for ev in ui.events() {
        match ev {
            Event::Text { id, text, paste } if !paste && *id == board_id => {
                for ch in text.chars() {
                    changed |= state.handle_key(parse_char_key(ch));
                }
            }
            Event::Key { id: Some(id), key } if *id == board_id => {
                let consumed = match key.key {
                    Key::Backspace | Key::Delete => state.handle_key(SudokuKey::Erase),
                    Key::Up => state.handle_key(SudokuKey::Up),
                    Key::Down => state.handle_key(SudokuKey::Down),
                    Key::Left => state.handle_key(SudokuKey::Left),
                    Key::Right => state.handle_key(SudokuKey::Right),
                    Key::Char(ch) if !key.mods.ctrl && !key.mods.alt && !has_text => {
                        state.handle_key(parse_char_key(ch))
                    }
                    _ => false,
                };
                changed |= consumed;
            }
            _ => {}
        }
    }
    changed
}

fn hit_btn<M: Clone>(
    ui: &mut Ui<'_, M>,
    key: &str,
    rect: Rect,
    name: &str,
    board_id: WidgetId,
    noop: M,
) -> Response {
    let id = ui.make_id(key);
    let mut spec = Spec::clickable(Role::Button, name, noop);
    spec.focus_as = Some(board_id);
    ui.widget(id, rect, spec)
}

pub fn view<M: Clone>(
    ui: &mut Ui<'_, M>,
    state: &mut SudokuState,
    area: Rect,
    take_focus: bool,
    noop: M,
) -> SudokuOutcome {
    let c = Colors::of(ui.theme());
    let mut out = SudokuOutcome::default();
    let board_id = ui.make_id("sudoku-board");
    if take_focus {
        ui.request_focus(board_id);
    }

    let mut actions: Vec<Action> = Vec::new();
    out.changed |= apply_keyboard(ui, board_id, state);

    let pad = 16.0;
    let max_w = (area.w - 2.0 * pad).clamp(240.0, 420.0);
    let left_x = area.x + (area.w - max_w) * 0.5;
    let mut y = area.y + 14.0;

    let top_h = 30.0;
    let mut dx = left_x;
    for diff in Difficulty::ALL {
        let label = tr(diff.label());
        let w = (ui.measure(label, &text_style(12.0, 600, false)).x + 22.0).max(58.0);
        let rect = Rect::new(dx, y, w, top_h);
        dx += w + 6.0;
        let r = hit_btn(ui, diff.label(), rect, label, board_id, noop.clone());
        let active = state.difficulty == diff;
        ui.fill(
            rect,
            10.0,
            if active {
                c.magenta
            } else if r.hovered {
                c.border
            } else {
                c.surface1
            },
        );
        if !active {
            ui.stroke(rect, 10.0, 1.0, c.border);
        }
        draw_centered(
            ui,
            label,
            rect,
            text_style(12.0, 600, false),
            if active { c.white } else { c.ink2 },
        );
        if r.clicked {
            actions.push(Action::Difficulty(diff));
        }
    }

    let new_rect = Rect::new(left_x + max_w - 30.0, y, 30.0, top_h);
    let new_resp = hit_btn(ui, "sudoku-new", new_rect, tr("New game"), board_id, noop.clone());
    ui.fill(new_rect, 8.0, if new_resp.hovered { c.border } else { c.surface1 });
    ui.stroke(new_rect, 8.0, 1.0, c.border);
    draw_centered(ui, "\u{21BB}", new_rect, text_style(14.0, 600, false), c.ink2);
    if new_resp.clicked {
        actions.push(Action::NewGame);
    }

    let pause_rect = Rect::new(new_rect.x - 34.0, y, 30.0, top_h);
    let pause_name = if state.paused { tr("Resume") } else { tr("Pause") };
    let pause_resp = hit_btn(ui, "sudoku-pause", pause_rect, pause_name, board_id, noop.clone());
    ui.fill(pause_rect, 8.0, if pause_resp.hovered { c.border } else { c.surface1 });
    ui.stroke(pause_rect, 8.0, 1.0, c.border);
    let pause_lbl = if state.paused { "\u{25B6}" } else { "\u{2759}\u{2759}" };
    draw_centered(ui, pause_lbl, pause_rect, text_style(10.5, 700, false), c.ink2);
    if pause_resp.clicked {
        actions.push(Action::TogglePause);
    }

    let timer_rect = Rect::new(pause_rect.x - 76.0, y, 70.0, top_h);
    ui.fill(timer_rect, 8.0, c.surface1);
    ui.stroke(timer_rect, 8.0, 1.0, c.border);
    let time_text = format!("\u{23F1} {}", state.format_time());
    draw_centered(ui, &time_text, timer_rect, text_style(11.5, 600, true), c.ink2);

    y += top_h + 12.0;

    let ctrl_and_nums_h = 34.0 + 10.0 + 38.0 + 22.0;
    let avail_grid_h = (area.bottom() - y - ctrl_and_nums_h).max(180.0);
    let grid_side = (max_w.min(avail_grid_h) / 9.0).floor() * 9.0;
    let grid_x = area.x + (area.w - grid_side) * 0.5;
    let grid_rect = Rect::new(grid_x, y, grid_side, grid_side);
    let cell_side = grid_side / 9.0;

    let board_spec = Spec {
        focus_as: Some(board_id),
        ..Spec::focusable(Role::Group, tr("Sudoku"))
    };
    ui.widget(board_id, grid_rect, board_spec);

    ui.fill(grid_rect, 10.0, c.surface1);
    let sel_val = state.selected.and_then(|i| {
        let v = state.grid[i].value;
        (v != 0).then_some(v)
    });

    ui.clip(grid_rect, 10.0, |ui| {
        for idx in 0..81 {
            let r = idx / 9;
            let col = idx % 9;
            let cell_rect = Rect::new(
                grid_rect.x + col as f32 * cell_side,
                grid_rect.y + r as f32 * cell_side,
                cell_side,
                cell_side,
            );
            let resp = hit_btn(ui, &format!("c-{idx}"), cell_rect, &format!("{} {idx}", tr("Cell")), board_id, noop.clone());
            if resp.clicked {
                actions.push(Action::SelectCell(idx));
            }
            let cell = &state.grid[idx];
            let selected = state.selected == Some(idx);
            let conflict = state.has_conflict(idx);
            let same_peer = state.selected.is_some_and(|s| {
                s != idx && (s / 9 == r || s % 9 == col || ((s / 9) / 3 == r / 3 && (s % 9) / 3 == col / 3))
            });
            let same_num = sel_val.is_some_and(|v| cell.value == v && !selected);

            if selected {
                ui.fill(cell_rect, 0.0, c.magenta);
            } else if conflict {
                ui.fill(cell_rect, 0.0, c.conflict_bg);
            } else if same_num {
                ui.fill(cell_rect, 0.0, c.magenta.with_alpha(0.16));
            } else if same_peer || resp.hovered {
                ui.fill(cell_rect, 0.0, c.peer_bg);
            }

            if !state.paused {
                if cell.value != 0 {
                    let fg = if selected {
                        c.white
                    } else if conflict {
                        c.conflict_fg
                    } else if cell.fixed {
                        c.ink1
                    } else {
                        c.user_digit
                    };
                    let weight = if cell.fixed { 700 } else { 600 };
                    let fs = (cell_side * 0.48).clamp(13.0, 22.0);
                    draw_centered(ui, &cell.value.to_string(), cell_rect, text_style(fs, weight, false), fg);
                } else if cell.notes != 0 {
                    let sub = cell_side / 3.0;
                    let nfs = (sub * 0.68).clamp(7.5, 10.5);
                    for d in 1u8..=9 {
                        if cell.has_note(d) {
                            let nr = ((d - 1) / 3) as f32;
                            let nc = ((d - 1) % 3) as f32;
                            let note_rect = Rect::new(cell_rect.x + nc * sub, cell_rect.y + nr * sub, sub, sub);
                            let fg = if selected { c.white } else { c.ink4 };
                            draw_centered(ui, &d.to_string(), note_rect, text_style(nfs, 500, false), fg);
                        }
                    }
                }
            }
        }

        for i in 1..9 {
            let pos = i as f32 * cell_side;
            let thick = i % 3 == 0;
            let w = if thick { 1.8 } else { 0.8 };
            let col = if thick { c.ink5.with_alpha(0.7) } else { c.border };
            ui.line(
                Point::new(grid_rect.x + pos, grid_rect.y),
                Point::new(grid_rect.x + pos, grid_rect.bottom()),
                w,
                col,
            );
            ui.line(
                Point::new(grid_rect.x, grid_rect.y + pos),
                Point::new(grid_rect.right(), grid_rect.y + pos),
                w,
                col,
            );
        }

        if state.paused || state.won {
            ui.fill(grid_rect, 0.0, c.surface0.with_alpha(0.88));
            let title = if state.won { tr("Puzzle solved!") } else { tr("Paused") };
            let title_r = Rect::new(grid_rect.x + 20.0, grid_rect.center().y - 36.0, grid_rect.w - 40.0, 26.0);
            draw_centered(ui, title, title_r, text_style(18.0, 700, false), c.ink1);
            let sub_r = Rect::new(grid_rect.x + 20.0, title_r.bottom() + 4.0, grid_rect.w - 40.0, 18.0);
            let sub = format!("{} · {} {}", state.format_time(), state.hints_used, tr("hints"));
            draw_centered(ui, &sub, sub_r, text_style(12.0, 400, false), c.ink4);
            let btn_rect = Rect::new(grid_rect.center().x - 68.0, sub_r.bottom() + 14.0, 136.0, 32.0);
            let btn_label = if state.won { tr("New game") } else { tr("Resume") };
            let r = hit_btn(ui, "sudoku-overlay-btn", btn_rect, btn_label, board_id, noop.clone());
            ui.fill(btn_rect, 10.0, c.magenta);
            draw_centered(ui, btn_label, btn_rect, text_style(12.5, 600, false), c.white);
            if r.clicked {
                actions.push(if state.won { Action::NewGame } else { Action::TogglePause });
            }
        }
    });
    ui.stroke(grid_rect, 10.0, 1.5, c.ink5.with_alpha(0.55));

    y = grid_rect.bottom() + 12.0;

    let ctrl_w = (max_w - 16.0) / 3.0;
    let ctrl_h = 32.0;
    let notes_label = format!("\u{270E} {} (P)", tr("Notes"));
    let hint_label = format!("\u{1F4A1} {} ({})", tr("Hint"), state.hints_used);
    let clear_label = format!("\u{232B} {}", tr("Clear"));
    let ctrls = [
        ("ctrl-notes", notes_label, Action::ToggleNotes, state.notes_mode),
        ("ctrl-hint", hint_label, Action::Hint, false),
        ("ctrl-clear", clear_label, Action::Clear, false),
    ];
    for (i, (key, label, act, active)) in ctrls.into_iter().enumerate() {
        let rect = Rect::new(left_x + i as f32 * (ctrl_w + 8.0), y, ctrl_w, ctrl_h);
        let r = hit_btn(ui, key, rect, &label, board_id, noop.clone());
        ui.fill(
            rect,
            10.0,
            if active {
                c.magenta
            } else if r.hovered {
                c.border
            } else {
                c.surface1
            },
        );
        if !active {
            ui.stroke(rect, 10.0, 1.0, c.border);
        }
        draw_centered(
            ui,
            &label,
            rect,
            text_style(11.5, 600, false),
            if active { c.white } else { c.ink2 },
        );
        if r.clicked {
            actions.push(act);
        }
    }

    y += ctrl_h + 10.0;

    let gap = 5.0;
    let num_w = (max_w - gap * 8.0) / 9.0;
    let num_h = 36.0;
    for d in 1u8..=9 {
        let rect = Rect::new(left_x + f32::from(d - 1) * (num_w + gap), y, num_w, num_h);
        let label = d.to_string();
        let r = hit_btn(ui, &format!("num-{d}"), rect, &label, board_id, noop.clone());
        ui.fill(rect, 8.0, if r.hovered { c.border } else { c.surface1 });
        ui.stroke(rect, 8.0, 1.0, c.border);
        draw_centered(ui, &label, rect, text_style(15.0, 700, false), c.ink1);
        if r.clicked {
            actions.push(Action::Digit(d));
        }
    }

    for act in actions {
        match act {
            Action::Difficulty(diff) => {
                *state = SudokuState::new(diff, random_seed());
                out.changed = true;
            }
            Action::TogglePause => {
                state.toggle_pause();
                out.changed = true;
            }
            Action::NewGame => {
                *state = SudokuState::new(state.difficulty, random_seed());
                out.changed = true;
            }
            Action::SelectCell(idx) => {
                state.select(idx);
            }
            Action::ToggleNotes => {
                state.toggle_notes();
                out.changed = true;
            }
            Action::Hint => {
                out.changed |= state.hint();
            }
            Action::Clear => {
                out.changed |= state.erase();
            }
            Action::Digit(d) => {
                out.changed |= state.input_digit(d);
            }
        }
    }
    out
}

pub fn render(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let mut state = sample();
    let (w, h) = (460.0, 560.0);
    let bg = theme.popup_solid;
    let bytes = echo_gfx::render_png(w, h, scale, None, |p| {
        let all = echo_gfx::Rect::new(0.0, 0.0, w, h);
        p.fill_rounded_rect(all, 0.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
        let mut canvas = PainterCanvas::new(p);
        let mut session = Session::<()>::new();
        let bounds = Rect::new(0.0, 0.0, w, h);
        for _ in 0..2 {
            let events = session.step(&Input::default());
            let mut rec = echo_ui::RecordingCanvas::new();
            session.paint(&mut rec, theme, scale, &Input::default(), &events, bounds, |ui| {
                view(ui, &mut state, bounds, false, ());
            });
        }
        session.paint(&mut canvas, theme, scale, &Input::default(), &[], bounds, |ui| {
            view(ui, &mut state, bounds, false, ());
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Input, Key, KeyPress, RecordingCanvas, Session};

    fn paint_step(session: &mut Session<()>, state: &mut SudokuState, input: &Input, take_focus: bool) -> SudokuOutcome {
        let bounds = Rect::new(0.0, 0.0, 460.0, 560.0);
        let theme = Theme::dark();
        let events = session.step(input);
        let mut canvas = RecordingCanvas::new();
        let mut out = SudokuOutcome::default();
        session.paint(&mut canvas, &theme, 1.0, input, &events, bounds, |ui| {
            out = view(ui, state, bounds, take_focus, ());
        });
        out
    }

    #[test]
    fn keyboard_digit_notes_arrows_and_backspace_work_in_view() {
        let mut state = sample();
        let empty = (0..81).find(|&i| !state.grid[i].fixed).expect("empty");
        state.select(empty);
        let mut session = Session::new();

        paint_step(&mut session, &mut state, &Input::default(), true);
        let out = paint_step(&mut session, &mut state, &Input::default().with_text("5"), false);
        assert!(out.changed);
        assert_eq!(state.grid[empty].value, 5);

        let out = paint_step(
            &mut session,
            &mut state,
            &Input::default().with_key(KeyPress::plain(Key::Backspace)),
            false,
        );
        assert!(out.changed);
        assert_eq!(state.grid[empty].value, 0);

        paint_step(
            &mut session,
            &mut state,
            &Input::default().with_key(KeyPress::plain(Key::Char('p'))),
            false,
        );
        assert!(state.notes_mode);
        paint_step(&mut session, &mut state, &Input::default().with_text("3"), false);
        assert!(state.grid[empty].has_note(3));

        state.select(0);
        paint_step(
            &mut session,
            &mut state,
            &Input::default().with_key(KeyPress::plain(Key::Right)),
            false,
        );
        assert_eq!(state.selected, Some(1));
    }
}
