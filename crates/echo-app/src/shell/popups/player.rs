//! "What do you listen with?": the players found on this PC, or any installed app, for the idle
//! music widget. The work behind it is in `shell/music_player.rs`.

use std::collections::HashMap;

use echo_core::hub::PlayerChoice;
use echo_core::i18n::tr;
use echo_core::music_player::{filter, Player};
use echo_core::textbox::TextBox;
use echo_ui::{Color, ImageId, Key, Rect, Role, Spec, TextAlign, TextStyle, ThemeKind, Ui};

use super::{edit_key, field, ghost, lucide, text, tool_header, BarData, Icon, KeyOutcome, Msg};

const WIDTH: i32 = 340;
const HEADER: f32 = 53.0;
const PAD: f32 = 12.0;
const ROW: f32 = 40.0;
/// Rows shown at once; the wheel and the arrows bring the others.
const ROWS: usize = 7;
const NOTE: f32 = 46.0;
const EMPTY: f32 = 52.0;
const FIELD: f32 = 34.0;
const GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlayerMsg {
    /// The idle widget was clicked: bring the chosen player up.
    Open,
    /// A row of the chooser.
    Pick(usize),
    /// "Echo radio / music panel".
    Echo,
    /// "Don't open anything".
    Nothing,
    Other,
    Back,
    Close,
    /// Wheel notches over the list, down is positive.
    Wheel(f32),
}

/// The chosen player as the bar shows it, and the chooser.
#[derive(Clone, Debug, Default)]
pub struct PlayerCard {
    pub choice: PlayerChoice,
    /// It was started a moment ago.
    pub starting: bool,
    /// Players on this PC; `None` while they are looked for.
    pub found: Option<Vec<Player>>,
    /// Every installed app, for "Other app".
    pub apps: Vec<Player>,
    /// "Other app" is open.
    pub other: bool,
    pub query: TextBox,
    /// The row the arrows are on.
    pub picked: Option<usize>,
    pub top: usize,
    /// Why the chooser opened by itself.
    pub note: String,
    /// Row icons by target.
    pub icons: HashMap<String, ImageId>,
}

impl PlayerCard {
    /// What the list holds now.
    pub fn list(&self) -> Vec<&Player> {
        if self.other {
            filter(&self.apps, self.query.text()).into_iter().map(|i| &self.apps[i]).collect()
        } else {
            self.found.iter().flatten().collect()
        }
    }

    /// The rows on screen.
    pub fn visible(&self) -> Vec<(usize, &Player)> {
        self.list().into_iter().enumerate().skip(self.top).take(ROWS).collect()
    }

    fn show(&mut self, other: bool) {
        (self.other, self.query, self.picked, self.top) = (other, TextBox::new(), None, 0);
    }

    pub fn apply(&mut self, msg: PlayerMsg) {
        match msg {
            PlayerMsg::Other => self.show(true),
            PlayerMsg::Back => self.show(false),
            PlayerMsg::Wheel(notches) => {
                let last = self.list().len().saturating_sub(ROWS);
                self.top = (self.top as f32 + notches * 2.0).round().clamp(0.0, last as f32) as usize;
            }
            PlayerMsg::Open | PlayerMsg::Pick(_) | PlayerMsg::Echo | PlayerMsg::Nothing | PlayerMsg::Close => {}
        }
    }

    /// Escape on "Other app" goes back to the players.
    pub(super) fn escape(&mut self) -> bool {
        let other = self.other;
        if other {
            self.show(false);
        }
        other
    }

    /// The search for apps is over.
    pub fn loaded(&mut self, found: Vec<Player>, apps: Vec<Player>) {
        (self.found, self.apps) = (Some(found), apps);
        // The rows are others now.
        self.narrowed();
    }

    fn step(&mut self, down: bool) {
        let list = self.list().len();
        // The players are followed by Echo radio and "Don't open anything".
        let count = list + if self.other { 0 } else { 2 };
        if count == 0 {
            return;
        }
        let at = match (self.picked, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(i), true) => (i + 1).min(count - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.picked = Some(at);
        let at = at.min(list.saturating_sub(1));
        self.top = self.top.clamp((at + 1).saturating_sub(ROWS), at);
    }

    /// The query changed: Enter takes the best row.
    fn narrowed(&mut self) {
        self.top = 0;
        self.picked = (!self.query.text().trim().is_empty() && !self.list().is_empty()).then_some(0);
    }

    pub(super) fn key(&mut self, (key, shift, ctrl): (Key, bool, bool), paste: Option<&str>) -> KeyOutcome {
        match key {
            Key::Down | Key::Up => self.step(key == Key::Down),
            Key::Enter => {
                let list = self.list().len();
                return match self.picked {
                    Some(i) if i < list => KeyOutcome::Send(Msg::Player(PlayerMsg::Pick(i))),
                    Some(i) if i == list && !self.other => KeyOutcome::Send(Msg::Player(PlayerMsg::Echo)),
                    Some(i) if i == list + 1 && !self.other => KeyOutcome::Send(Msg::Player(PlayerMsg::Nothing)),
                    _ => KeyOutcome::Panel,
                };
            }
            Key::Tab => {
                // From here on Enter belongs to the focused button.
                self.picked = None;
                return KeyOutcome::Panel;
            }
            _ if self.other => {
                if edit_key(&mut self.query, key, shift, ctrl, paste) {
                    self.narrowed();
                }
            }
            Key::Space => return KeyOutcome::Panel,
            _ => {}
        }
        KeyOutcome::Handled
    }

    pub(super) fn typed(&mut self, text: &str) {
        if self.other {
            self.query.insert(text);
            self.narrowed();
        }
    }
}

/// Height of the rows, or of the line said instead of them.
fn list_height(card: &PlayerCard) -> f32 {
    let rows = card.list().len().min(ROWS);
    match () {
        // The list does not jump while a name is typed.
        () if card.other => ROWS as f32 * ROW,
        () if rows == 0 => EMPTY,
        () => rows as f32 * ROW,
    }
}

pub fn size(data: &BarData) -> (i32, i32) {
    let card = &data.actions.player;
    let note = if card.note.is_empty() || card.other { 0.0 } else { NOTE };
    let extras = if card.other { 0.0 } else { 2.0 * ROW };
    (WIDTH, (HEADER + PAD + note + FIELD + GAP + list_height(card) + extras + PAD).ceil() as i32)
}

pub fn player_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut card = data.actions.player.clone();
    paint_player(ui, &mut card, r);
}

pub fn player_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) {
    paint_player(ui, &mut data.actions.player, r);
}

fn paint_player(ui: &mut Ui<Msg>, card: &mut PlayerCard, r: Rect) {
    let t = ui.theme();
    let send = |m| Msg::Player(m);
    let title = if card.other { tr("Other app") } else { tr("What do you listen with?") };
    let body = tool_header(ui, r, Icon::Music, title, send(PlayerMsg::Close));
    let mut at = Rect::new(body.x + PAD, body.y + PAD, body.w - 2.0 * PAD, FIELD);
    if card.other {
        let back = Rect::new(at.x, at.y, FIELD, FIELD);
        ghost(ui, "back", back, tr("Back"), send(PlayerMsg::Back));
        lucide::draw(ui, Icon::ArrowLeft, back, 16.0, t.text_dim);
        let input = Rect::new(back.right() + 6.0, at.y, at.right() - back.right() - 6.0, FIELD);
        ui.fill(input, 10.0, if t.kind == ThemeKind::Light { t.input_bg } else { Color::rgba(0.0, 0.0, 0.0, 0.4) });
        ui.stroke(input, 10.0, 1.0, t.accent_line);
        let inner = Rect::new(input.x + 12.0, input.y, input.w - 24.0, input.h);
        field(ui, inner, tr("Search apps"), &mut card.query, tr("Search apps"), TextStyle::new(13.0, 400));
        at.y = input.bottom() + GAP;
    } else if !card.note.is_empty() {
        let note = Rect::new(at.x, at.y, at.w, NOTE - GAP);
        ui.fill(note, 10.0, t.fill);
        let id = ui.make_id("note");
        ui.a11y_text(id, Role::Text, &card.note, note);
        let line = Rect::new(note.x + 10.0, note.y, note.w - 20.0, note.h);
        text(ui, &card.note, line, 12.0, 400, t.warn, TextAlign::Start);
        at.y = note.bottom() + GAP;
    }
    let area = Rect::new(at.x, at.y, at.w, list_height(card));
    rows(ui, card, area);
    if !card.other {
        let echo_r = Rect::new(area.x, area.bottom(), area.w, ROW);
        let echo_current = matches!(card.choice, PlayerChoice::Echo);
        let echo_picked = card.picked == Some(card.list().len());
        let echo_icon =
            row(ui, "echo", echo_r, tr("Echo radio / music panel"), (echo_current, echo_picked), PlayerMsg::Echo);
        lucide::draw(ui, Icon::RadioTower, echo_icon, 18.0, Color::hex(0xec4899, 1.0));
        let nothing = Rect::new(area.x, echo_r.bottom(), area.w, ROW);
        let name = tr("Don't open anything");
        let nothing_current = matches!(card.choice, PlayerChoice::Nothing);
        let picked = card.picked == Some(card.list().len() + 1);
        let icon = row(ui, "nothing", nothing, name, (nothing_current, picked), PlayerMsg::Nothing);
        lucide::draw(ui, Icon::Ban, icon, 18.0, t.text_dim);
        let other = Rect::new(area.x, nothing.bottom() + GAP, area.w, FIELD);
        ui.fill(other, 10.0, t.fill);
        ghost(ui, "other", other, tr("Other app…"), send(PlayerMsg::Other));
        text(ui, tr("Other app…"), other, 13.0, 400, t.text, TextAlign::Center);
    }
}

/// A choice of the list without its icon; returns the icon's place.
fn row(ui: &mut Ui<Msg>, key: &str, r: Rect, name: &str, (current, picked): (bool, bool), msg: PlayerMsg) -> Rect {
    let t = ui.theme();
    let id = ui.make_id(key);
    let mut spec = Spec::clickable(Role::MenuItem, name, Msg::Player(msg));
    spec.checked = current.then_some(true);
    spec.selected = picked;
    let state = ui.widget(id, r, spec);
    if state.hovered || state.pressed || picked {
        ui.fill(r, 8.0, t.hover);
    }
    if state.focus_visible {
        ui.stroke(r, 8.0, 2.0, t.accent);
    }
    let icon = Rect::new(r.x + 8.0, r.y + 8.0, 24.0, 24.0);
    let label = Rect::new(icon.right() + 10.0, r.y, r.right() - icon.right() - 44.0, r.h);
    text(ui, name, label, 13.0, 400, t.text, TextAlign::Start);
    if current {
        lucide::draw(ui, Icon::Check, Rect::new(r.right() - 28.0, r.y, 16.0, r.h), 16.0, t.accent);
    }
    icon
}

fn rows(ui: &mut Ui<Msg>, card: &PlayerCard, area: Rect) {
    let t = ui.theme();
    let list = card.list();
    if list.is_empty() {
        let line = match () {
            () if card.found.is_none() => tr("Loading…"),
            () if card.other => tr("Nothing found. Try another name"),
            () => tr("No music players found on this PC"),
        };
        let id = ui.make_id("empty");
        let at = Rect::new(area.x, area.y, area.w, EMPTY - GAP);
        ui.a11y_text(id, Role::Text, line, at);
        return text(ui, line, at, 13.0, 400, t.text_dim, TextAlign::Center);
    }
    for (n, (i, p)) in card.visible().into_iter().enumerate() {
        let at = Rect::new(area.x, area.y + n as f32 * ROW, area.w, ROW);
        let current = matches!(&card.choice, PlayerChoice::App(c) if c.target.eq_ignore_ascii_case(&p.target));
        let state = (current, card.picked == Some(i));
        let icon = ui.with_id(&("row", i), |ui| row(ui, "pick", at, &p.name, state, PlayerMsg::Pick(i)));
        match card.icons.get(&p.target) {
            Some(id) => ui.image(*id, icon),
            None if card.other => ui.glyph('\u{E8A5}', icon, t.text_dim),
            None => lucide::draw(ui, Icon::Music, icon, 18.0, t.text_dim),
        }
    }
    if list.len() > ROWS {
        // How far down the list is.
        let h = area.h * ROWS as f32 / list.len() as f32;
        let y = area.y + (area.h - h) * card.top as f32 / (list.len() - ROWS) as f32;
        ui.fill(Rect::new(area.right() + 4.0, y, 3.0, h), 1.5, t.divider);
    }
}
