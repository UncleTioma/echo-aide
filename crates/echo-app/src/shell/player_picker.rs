use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use echo_core::{
    hub::PlayerChoice,
    i18n::{tr, tr_args},
    music_player::{self, filter, Player},
    textbox::TextBox,
};
use echo_platform::{
    icons::{lnk, IconBitmap, IconService, IconSource},
    scan::{scan_sources, ScanOptions},
    uiloop::{post, Event},
    warn,
};
use echo_ui::{Color, ImageId, Point, Rect, Role, Shadow, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

use crate::shell::{
    alias_form_view::popover,
    chat::style::{hex, text, Palette},
    lucide::{self, Icon},
};

const WIDTH: f32 = 340.0;
const HEADER_H: f32 = 46.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 38.0;
const ROWS: usize = 6;
const NOTE_H: f32 = 42.0;
const EMPTY_H: f32 = 44.0;
const FIELD_H: f32 = 34.0;
const GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerEvent {
    Pick(usize),
    Echo,
    Nothing,
    Unset,
    Other,
    Back,
    Close,
}

#[derive(Default)]
pub struct PlayerPicker {
    pub open: bool,
    pub other: bool,
    pub query: TextBox,
    pub found: Option<Vec<Player>>,
    pub apps: Vec<Player>,
    pub top: usize,
    pub note: String,
    pub icons: HashMap<String, ImageId>,
    pub focus: bool,
}

impl PlayerPicker {
    pub fn visible_targets(&self) -> Vec<String> {
        if self.other {
            filter(&self.apps, self.query.text())
                .into_iter()
                .skip(self.top)
                .take(ROWS)
                .map(|i| self.apps[i].target.clone())
                .collect()
        } else {
            self.found.iter().flatten().skip(self.top).take(ROWS).map(|p| p.target.clone()).collect()
        }
    }

    pub fn list_len(&self) -> usize {
        if self.other {
            filter(&self.apps, self.query.text()).len()
        } else {
            self.found.as_ref().map_or(0, Vec::len)
        }
    }

    pub fn scroll(&mut self, notches: f32) {
        let last = self.list_len().saturating_sub(ROWS);
        self.top = (self.top as f32 + notches * 2.0).round().clamp(0.0, last as f32) as usize;
    }

    pub fn picked_app(&self, index: usize) -> Option<Player> {
        if self.other {
            self.apps.get(index).cloned()
        } else {
            self.found.as_ref().and_then(|v| v.get(index)).cloned()
        }
    }

    pub fn enter_other(&mut self) {
        self.other = true;
        self.query = TextBox::new();
        self.top = 0;
        self.focus = true;
    }

    pub fn back(&mut self) {
        self.other = false;
        self.query = TextBox::new();
        self.top = 0;
    }

    pub fn escape(&mut self) -> bool {
        if self.other {
            self.back();
            true
        } else {
            false
        }
    }
}

pub enum Reply {
    Scanned { found: Vec<Player>, apps: Vec<Player> },
    RowIcons(Vec<(String, Option<Arc<IconBitmap>>)>),
    ChosenIcon(String, Option<Arc<IconBitmap>>),
    Missing(Player),
    Failed(Player),
}

pub struct PollResult {
    pub changed: bool,
    pub missing: Option<Player>,
    pub failed: Option<Player>,
}

pub struct PlayerWorker {
    rxs: Vec<Receiver<Reply>>,
    asked: HashSet<String>,
    chosen_asked: Option<String>,
    loading_icons: bool,
    images: HashMap<ImageId, echo_gfx::Image>,
    base_image: u32,
    next_image: u32,
}

impl PlayerWorker {
    pub fn new(base_image: u32) -> Self {
        Self {
            rxs: Vec::new(),
            asked: HashSet::new(),
            chosen_asked: None,
            loading_icons: false,
            images: HashMap::new(),
            base_image,
            next_image: base_image,
        }
    }

    pub fn images(&self) -> &HashMap<ImageId, echo_gfx::Image> {
        &self.images
    }

    pub fn clear_chosen(&mut self) {
        self.chosen_asked = None;
    }

    pub fn set_chosen_asked(&mut self, target: Option<String>) {
        self.chosen_asked = target;
    }

    pub fn open(&mut self, picker: &mut PlayerPicker, note: String, keep_icon: Option<ImageId>) {
        self.close(picker, keep_icon);
        picker.open = true;
        picker.other = false;
        picker.query = TextBox::new();
        picker.top = 0;
        picker.note = note;
        picker.focus = true;
        picker.apps.clear();
        if echo_platform::quiet::quiet() {
            picker.found = Some(Vec::new());
            return;
        }
        picker.found = None;
        let (tx, rx) = channel();
        self.rxs.push(rx);
        let _ = std::thread::Builder::new().name("echo-player-scan".into()).spawn(move || {
            use echo_core::catalog::Source;
            let (raw, _) = scan_sources(&ScanOptions::default(), &[Source::Shortcuts, Source::AppsFolder]);
            let apps = music_player::apps(&raw);
            let found = music_player::players(&apps);
            let _ = tx.send(Reply::Scanned { found, apps });
            post(Event::WorkerReady);
        });
    }

    pub fn close(&mut self, picker: &mut PlayerPicker, keep_icon: Option<ImageId>) {
        picker.open = false;
        picker.other = false;
        picker.query = TextBox::new();
        picker.top = 0;
        picker.note.clear();
        picker.focus = false;
        self.asked.clear();
        self.loading_icons = false;
        for (_, id) in picker.icons.drain() {
            if Some(id) != keep_icon {
                self.images.remove(&id);
            }
        }
    }

    pub fn launch(&mut self, player: Player) {
        let (tx, rx) = channel();
        self.rxs.push(rx);
        let _ = std::thread::Builder::new().name("echo-player-launch".into()).spawn(move || {
            let path = Path::new(&player.target);
            let linked = lnk::read(path).map(|l| l.target).unwrap_or_default();
            let ids = || {
                if echo_platform::quiet::quiet() {
                    Vec::new()
                } else {
                    scan_sources(&ScanOptions::default(), &[echo_core::catalog::Source::AppsFolder])
                        .0
                        .apps_folder
                        .into_iter()
                        .map(|a| a.1)
                        .collect()
                }
            };
            if !music_player::installed(&player.target, &linked, |f| Path::new(f).exists(), ids) {
                let _ = tx.send(Reply::Missing(player));
                post(Event::WorkerReady);
                return;
            }
            if !echo_platform::quiet::quiet() {
                if let Err(e) = echo_platform::launcher::open(&player.target, "", None, false) {
                    warn!("hub music player: {e}");
                    let _ = tx.send(Reply::Failed(player));
                    post(Event::WorkerReady);
                }
            }
        });
    }

    fn alloc_image(&mut self, bitmap: &IconBitmap) -> ImageId {
        let id = ImageId(self.next_image);
        let max_image = self.base_image | 0x00ff_ffff;
        self.next_image = if self.next_image >= max_image { self.base_image } else { self.next_image + 1 };
        self.images.insert(id, echo_gfx::Image::from_pbgra(bitmap.width, bitmap.height, bitmap.bgra.clone()));
        id
    }

    pub fn poll(
        &mut self,
        picker: &mut PlayerPicker,
        choice: &PlayerChoice,
        chosen_icon: &mut Option<ImageId>,
        dir: Option<&Path>,
        scale: f32,
        active: bool,
    ) -> PollResult {
        let mut changed = false;
        let mut missing = None;
        let mut failed = None;
        let mut replies = Vec::new();
        self.rxs.retain(|rx| {
            let mut keep = true;
            loop {
                match rx.try_recv() {
                    Ok(msg) => replies.push(msg),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        keep = false;
                        break;
                    }
                }
            }
            keep
        });
        for reply in replies {
            changed = true;
            match reply {
                Reply::Scanned { found, apps } if picker.open => {
                    picker.found = Some(found);
                    picker.apps = apps;
                }
                Reply::RowIcons(icons) => {
                    self.loading_icons = false;
                    if picker.open {
                        for (target, bitmap) in icons {
                            if let Some(b) = bitmap.filter(|_| self.asked.contains(&target)) {
                                let id = self.alloc_image(&b);
                                if let Some(old) = picker.icons.insert(target, id) {
                                    if Some(old) != *chosen_icon {
                                        self.images.remove(&old);
                                    }
                                }
                            }
                        }
                    }
                }
                Reply::ChosenIcon(target, bitmap) => {
                    if let PlayerChoice::App(p) = choice {
                        if p.target == target {
                            if let Some(b) = bitmap {
                                let id = self.alloc_image(&b);
                                if let Some(old) = chosen_icon.replace(id) {
                                    if !picker.icons.values().any(|&v| v == old) {
                                        self.images.remove(&old);
                                    }
                                }
                            }
                        }
                    }
                }
                Reply::Missing(player) => {
                    if matches!(choice, PlayerChoice::App(p) if p == &player) {
                        missing = Some(player);
                    }
                }
                Reply::Failed(player) => {
                    if matches!(choice, PlayerChoice::App(p) if p == &player) {
                        failed = Some(player);
                    }
                }
                Reply::Scanned { .. } => {}
            }
        }
        if !active {
            if picker.open {
                self.close(picker, *chosen_icon);
            }
            return PollResult { changed, missing, failed };
        }
        match choice {
            PlayerChoice::App(p) => {
                if chosen_icon.is_none() && self.chosen_asked.as_deref() != Some(p.target.as_str()) {
                    if let Some(dir) = dir {
                        let target = p.target.clone();
                        self.chosen_asked = Some(target.clone());
                        let dir = dir.to_path_buf();
                        let px = (20.0 * scale).ceil().max(20.0) as u32;
                        let (tx, rx) = channel();
                        self.rxs.push(rx);
                        let _ = std::thread::Builder::new().name("echo-player-icon".into()).spawn(move || {
                            let icons = IconService::new(&dir, 256 * 1024);
                            let bitmap = icons.get(&IconSource::from_target(&target), px, true);
                            let _ = tx.send(Reply::ChosenIcon(target, bitmap));
                            post(Event::WorkerReady);
                        });
                    }
                }
            }
            _ => {
                self.chosen_asked = None;
                if let Some(old) = chosen_icon.take() {
                    if !picker.icons.values().any(|&v| v == old) {
                        self.images.remove(&old);
                    }
                }
            }
        }
        if picker.open && !self.loading_icons {
            if let Some(dir) = dir {
                let wanted: Vec<String> =
                    picker.visible_targets().into_iter().filter(|t| !self.asked.contains(t)).collect();
                if !wanted.is_empty() {
                    self.loading_icons = true;
                    self.asked.extend(wanted.iter().cloned());
                    let dir = dir.to_path_buf();
                    let px = (22.0 * scale).ceil().max(22.0) as u32;
                    let (tx, rx) = channel();
                    self.rxs.push(rx);
                    let _ = std::thread::Builder::new().name("echo-player-icons".into()).spawn(move || {
                        let icons = IconService::new(&dir, 256 * 1024);
                        let loaded = wanted
                            .into_iter()
                            .map(|t| {
                                let b = icons.get(&IconSource::from_target(&t), px, true);
                                (t, b)
                            })
                            .collect();
                        let _ = tx.send(Reply::RowIcons(loaded));
                        post(Event::WorkerReady);
                    });
                }
            }
        }
        PollResult { changed, missing, failed }
    }
}

pub fn paint<A: Clone>(
    ui: &mut Ui<'_, A>,
    bounds: Rect,
    current_choice: &PlayerChoice,
    allow_unset: bool,
    picker: &mut PlayerPicker,
    action: impl Fn(PickerEvent) -> A,
) -> Option<PickerEvent> {
    let mut picked_event = None;
    let t = ui.theme().clone();
    let p = Palette::of(&t);
    ui.modal(bounds, "hub-player-backdrop");
    let outside = ui.make_id("hub-player-outside");
    let outside_hit = ui.widget(
        outside,
        bounds,
        Spec { focusable: false, ..Spec::clickable(Role::Pane, "", action(PickerEvent::Close)) },
    );
    if outside_hit.clicked {
        picked_event = Some(PickerEvent::Close);
    }
    ui.fill(bounds, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.28));

    let list_len = picker.list_len();
    let last = list_len.saturating_sub(ROWS);
    picker.top = picker.top.min(last);

    let list_h = if picker.other {
        ROWS as f32 * ROW_H
    } else if list_len == 0 {
        EMPTY_H
    } else {
        list_len.min(ROWS) as f32 * ROW_H
    };
    let note_h = if !picker.other && !picker.note.is_empty() { NOTE_H + GAP } else { 0.0 };
    let unset_h = if allow_unset { ROW_H } else { 0.0 };
    let body_h = if picker.other {
        PAD + FIELD_H + GAP + list_h + PAD
    } else {
        PAD + note_h + list_h + 9.0 + 2.0 * ROW_H + unset_h + GAP + FIELD_H + PAD
    };
    let w = WIDTH.min((bounds.w - 24.0).max(220.0));
    let h = (HEADER_H + body_h).min((bounds.h - 24.0).max(160.0));
    let panel = Rect::new(
        (bounds.center().x - w / 2.0).clamp(bounds.x + 12.0, (bounds.right() - w - 12.0).max(bounds.x + 12.0)),
        (bounds.center().y - h / 2.0).clamp(bounds.y + 12.0, (bounds.bottom() - h - 12.0).max(bounds.y + 12.0)),
        w,
        h,
    );

    let shadow = Shadow { dy: 16.0, blur: 36.0, color: Color::rgba(0.0, 0.0, 0.0, 0.32) };
    ui.shadow(popover::shrink(panel, 10.0), 16.0, &shadow);
    ui.block(panel, "hub-player-choice");
    let (fill, border) = popover::chrome(ui);
    ui.fill(panel, 16.0, fill);
    ui.stroke(popover::shrink(panel, 0.5), 16.0, 1.0, border);

    let header = Rect::new(panel.x, panel.y, panel.w, HEADER_H);
    let title_x = if picker.other {
        let back = Rect::new(header.x + 8.0, header.y + 7.0, 32.0, 32.0);
        let back_hit = hit_btn(ui, "hub-player-back", back, tr("Back"), action(PickerEvent::Back));
        if back_hit.hovered || back_hit.pressed {
            ui.fill(back, 8.0, t.hover);
        }
        if back_hit.clicked {
            picked_event = Some(PickerEvent::Back);
        }
        lucide::draw(ui, Icon::ArrowLeft, back, 16.0, t.text_dim);
        focus_ring(ui, &back_hit, 8.0);
        back.right() + 6.0
    } else {
        lucide::draw(ui, Icon::Music, Rect::new(header.x + 12.0, header.y + 13.0, 20.0, 20.0), 16.0, hex(0xec4899));
        header.x + 38.0
    };
    let close = Rect::new(header.right() - 40.0, header.y + 7.0, 32.0, 32.0);
    let title = if picker.other { tr("Other app") } else { tr("What do you listen with?") };
    draw_label(ui, title, Rect::new(title_x, header.y, close.x - title_x - 6.0, header.h), text(14.0, 600), p.ink1);
    let close_hit = hit_btn(ui, "hub-player-close", close, tr("Close"), action(PickerEvent::Close));
    if close_hit.hovered || close_hit.pressed {
        ui.fill(close, 8.0, t.hover);
    }
    if close_hit.clicked {
        picked_event = Some(PickerEvent::Close);
    }
    lucide::draw(ui, Icon::X, close, 16.0, t.text_dim);
    focus_ring(ui, &close_hit, 8.0);
    ui.line(Point::new(panel.x, header.bottom()), Point::new(panel.right(), header.bottom()), 1.0, p.tint(0.1));

    let mut y = header.bottom() + PAD;
    let inner_x = panel.x + PAD;
    let inner_w = panel.w - 2.0 * PAD;

    if picker.other {
        let input = Rect::new(inner_x, y, inner_w, FIELD_H);
        let field_bg = if t.kind == ThemeKind::Light { t.input_bg } else { Color::rgba(0.0, 0.0, 0.0, 0.35) };
        ui.fill(input, 10.0, field_bg);
        ui.stroke(input, 10.0, 1.0, t.accent_line);
        let before = picker.query.text().to_owned();
        let resp = ui.text_field_at(
            Rect::new(input.x + 4.0, input.y, input.w - 8.0, input.h),
            tr("Search apps"),
            &mut picker.query,
            tr("Search apps"),
        );
        if let Some(id) = resp.response.id.filter(|_| std::mem::take(&mut picker.focus)) {
            ui.request_focus(id);
        }
        if picker.query.text() != before {
            picker.top = 0;
        }
        let filtered = filter(&picker.apps, picker.query.text());
        let list_len = filtered.len();
        picker.top = picker.top.min(list_len.saturating_sub(ROWS));
        y = input.bottom() + GAP;
        let area = Rect::new(inner_x, y, inner_w, (panel.bottom() - PAD - y).max(ROW_H));
        let shown_rows = ((area.h / ROW_H).floor() as usize).clamp(1, ROWS);
        ui.clip(area, 0.0, |ui| {
            if filtered.is_empty() {
                let msg = if picker.found.is_none() { tr("Loading…") } else { tr("Nothing found. Try another name") };
                let id = ui.make_id("hub-player-empty-other");
                ui.a11y_text(id, Role::Text, msg, Rect::new(area.x, area.y, area.w, EMPTY_H));
                draw_centered(ui, msg, Rect::new(area.x, area.y, area.w, EMPTY_H), text(12.5, 400), p.ink3);
                return;
            }
            for (n, &app_idx) in filtered.iter().skip(picker.top).take(shown_rows).enumerate() {
                let app = &picker.apps[app_idx];
                let row_r = Rect::new(
                    area.x,
                    area.y + n as f32 * ROW_H,
                    area.w - if list_len > shown_rows { 8.0 } else { 0.0 },
                    ROW_H,
                );
                let current =
                    matches!(current_choice, PlayerChoice::App(c) if c.target.eq_ignore_ascii_case(&app.target));
                ui.with_id(&("hub-other-row", app_idx), |ui| {
                    let (icon_r, clicked) =
                        player_row(ui, "pick", row_r, &app.name, current, action(PickerEvent::Pick(app_idx)));
                    if clicked {
                        picked_event = Some(PickerEvent::Pick(app_idx));
                    }
                    match picker.icons.get(&app.target) {
                        Some(id) => ui.image(*id, icon_r),
                        None => ui.canvas().glyph('\u{E8A5}', icon_r, 15.0, p.ink3),
                    }
                });
            }
        });
        if list_len > shown_rows {
            let h = area.h * shown_rows as f32 / list_len as f32;
            let max_top = list_len.saturating_sub(shown_rows).max(1) as f32;
            let sy = area.y + (area.h - h) * (picker.top as f32 / max_top).min(1.0);
            ui.fill(Rect::new(area.right() - 3.0, sy, 3.0, h), 1.5, p.tint(0.22));
        }
        return picked_event;
    }

    if !picker.note.is_empty() {
        let note_r = Rect::new(inner_x, y, inner_w, NOTE_H);
        ui.fill(note_r, 10.0, p.tint(0.06));
        let id = ui.make_id("hub-player-note");
        ui.a11y_text(id, Role::Text, &picker.note, note_r);
        draw_label(
            ui,
            &picker.note,
            Rect::new(note_r.x + 10.0, note_r.y, note_r.w - 20.0, note_r.h),
            text(12.0, 400),
            t.warn,
        );
        y = note_r.bottom() + GAP;
    }

    let area = Rect::new(inner_x, y, inner_w, list_h);
    ui.clip(area, 0.0, |ui| match &picker.found {
        None => {
            let msg = tr("Loading…");
            let id = ui.make_id("hub-player-loading");
            ui.a11y_text(id, Role::Text, msg, area);
            draw_centered(ui, msg, area, text(12.5, 400), p.ink3);
        }
        Some(found) if found.is_empty() => {
            let msg = tr("No music players found on this PC");
            let id = ui.make_id("hub-player-none");
            ui.a11y_text(id, Role::Text, msg, area);
            draw_centered(ui, msg, area, text(12.5, 400), p.ink3);
        }
        Some(found) => {
            for (n, (i, player)) in found.iter().enumerate().skip(picker.top).take(ROWS).enumerate() {
                let row_r = Rect::new(
                    area.x,
                    area.y + n as f32 * ROW_H,
                    area.w - if found.len() > ROWS { 8.0 } else { 0.0 },
                    ROW_H,
                );
                let current =
                    matches!(current_choice, PlayerChoice::App(c) if c.target.eq_ignore_ascii_case(&player.target));
                ui.with_id(&("hub-player-row", i), |ui| {
                    let (icon_r, clicked) =
                        player_row(ui, "pick", row_r, &player.name, current, action(PickerEvent::Pick(i)));
                    if clicked {
                        picked_event = Some(PickerEvent::Pick(i));
                    }
                    match picker.icons.get(&player.target) {
                        Some(id) => ui.image(*id, icon_r),
                        None => lucide::draw(ui, Icon::Music, icon_r, 16.0, p.ink3),
                    }
                });
            }
        }
    });
    if list_len > ROWS {
        let h = area.h * ROWS as f32 / list_len as f32;
        let sy = area.y + (area.h - h) * picker.top as f32 / (list_len - ROWS) as f32;
        ui.fill(Rect::new(area.right() - 3.0, sy, 3.0, h), 1.5, p.tint(0.22));
    }

    let sep_y = area.bottom() + 4.0;
    ui.line(Point::new(inner_x, sep_y), Point::new(inner_x + inner_w, sep_y), 1.0, p.tint(0.1));
    let echo_r = Rect::new(inner_x, sep_y + 5.0, inner_w, ROW_H);
    let echo_current = matches!(current_choice, PlayerChoice::Echo);
    let (echo_icon, echo_clicked) = player_row(
        ui,
        "hub-player-echo",
        echo_r,
        tr("Echo radio / music panel"),
        echo_current,
        action(PickerEvent::Echo),
    );
    if echo_clicked {
        picked_event = Some(PickerEvent::Echo);
    }
    lucide::draw(ui, Icon::RadioTower, echo_icon, 16.0, hex(0xec4899));

    let nothing_r = Rect::new(inner_x, echo_r.bottom(), inner_w, ROW_H);
    let nothing_current = matches!(current_choice, PlayerChoice::Nothing);
    let (nothing_icon, nothing_clicked) = player_row(
        ui,
        "hub-player-nothing",
        nothing_r,
        tr("Don't open anything"),
        nothing_current,
        action(PickerEvent::Nothing),
    );
    if nothing_clicked {
        picked_event = Some(PickerEvent::Nothing);
    }
    lucide::draw(ui, Icon::Ban, nothing_icon, 15.0, t.text_dim);

    let mut bottom_row = nothing_r;
    if allow_unset {
        let unset_r = Rect::new(inner_x, nothing_r.bottom(), inner_w, ROW_H);
        let unset_current = matches!(current_choice, PlayerChoice::Unset);
        let (unset_icon, unset_clicked) = player_row(
            ui,
            "hub-player-unset",
            unset_r,
            tr("Ask on first click"),
            unset_current,
            action(PickerEvent::Unset),
        );
        if unset_clicked {
            picked_event = Some(PickerEvent::Unset);
        }
        lucide::draw(ui, Icon::RotateCcw, unset_icon, 15.0, t.text_dim);
        bottom_row = unset_r;
    }

    if let Some(id) = close_hit.id.filter(|_| std::mem::take(&mut picker.focus)) {
        ui.request_focus(id);
    }

    let other_r = Rect::new(inner_x, bottom_row.bottom() + GAP, inner_w, FIELD_H);
    let other_hit = hit_btn(ui, "hub-player-other", other_r, tr("Other app…"), action(PickerEvent::Other));
    ui.fill(other_r, 10.0, p.tint(if other_hit.hovered { 0.14 } else { 0.08 }));
    draw_centered(ui, tr("Other app…"), other_r, text(12.5, 500), p.ink1);
    focus_ring(ui, &other_hit, 10.0);
    if other_hit.clicked {
        picked_event = Some(PickerEvent::Other);
    }

    picked_event
}

pub fn sample(
    picker: &mut PlayerPicker,
    images: &mut HashMap<ImageId, echo_gfx::Image>,
    base_image: u32,
    other: bool,
    missing: bool,
) {
    let player = |name: &str| Player { name: name.into(), target: format!(r"C:\Apps\{name}.lnk"), ..Player::default() };
    let found: Vec<Player> = ["Spotify", "Deezer", "YouTube Music", "VLC media player"].map(player).into();
    let colors = [[30, 215, 96], [162, 84, 255], [235, 40, 40], [255, 136, 0]];
    for (n, (p, color)) in found.iter().zip(colors).enumerate() {
        let id = ImageId(base_image + n as u32);
        images.insert(id, crate::shell::sample_icons::dot(color));
        picker.icons.insert(p.target.clone(), id);
    }
    picker.apps =
        found.iter().cloned().chain(["Calculator", "Notepad", "Paint", "Photos", "Terminal"].map(player)).collect();
    picker.found = Some(found);
    picker.open = true;
    picker.other = other;
    if missing {
        picker.note = tr_args("{name} is no longer on this PC", &[("name", "Spotify")]);
    }
}

fn draw_label<A: Clone>(ui: &mut Ui<'_, A>, s: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(s, rect, &style, color, TextOpts::default());
}

fn draw_centered<A: Clone>(ui: &mut Ui<'_, A>, s: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(s, rect, &style, color, TextOpts { align: TextAlign::Center, ellipsis: true });
}

fn hit_btn<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, label: &str, msg: A) -> echo_ui::Response {
    let id = ui.make_id(key);
    ui.widget(id, r, Spec::clickable(Role::Button, label, msg))
}

fn focus_ring<A: Clone>(ui: &mut Ui<'_, A>, r: &echo_ui::Response, radius: f32) {
    if r.focus_visible {
        let color = ui.theme().focus_ring;
        ui.stroke(r.rect, radius, 2.0, color);
    }
}

fn player_row<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, name: &str, current: bool, msg: A) -> (Rect, bool) {
    let t = ui.theme();
    let p = Palette::of(t);
    let id = ui.make_id(key);
    let mut spec = Spec::clickable(Role::MenuItem, name, msg);
    spec.checked = current.then_some(true);
    let hit = ui.widget(id, r, spec);
    if hit.hovered || hit.pressed {
        ui.fill(r, 8.0, t.hover);
    }
    focus_ring(ui, &hit, 8.0);
    let icon = Rect::new(r.x + 8.0, r.y + (r.h - 22.0) / 2.0, 22.0, 22.0);
    let label = Rect::new(icon.right() + 10.0, r.y, (r.right() - icon.right() - 40.0).max(1.0), r.h);
    draw_label(ui, name, label, text(13.0, 400), p.ink1);
    if current {
        lucide::draw(ui, Icon::Check, Rect::new(r.right() - 28.0, r.y, 16.0, r.h), 16.0, t.accent);
    }
    (icon, hit.clicked)
}
