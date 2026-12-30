//! The tray widget: hosts the notification area icons while the bar shows that widget.

use std::cell::Cell;
use std::sync::mpsc;

use echo_core::{i18n::tr, paths, screen_side::Rect as Px};
use echo_platform::tray::{TrayClick, TrayConfig, TrayEvent, TrayHost};
use echo_ui::{ImageId, Rect, Role, Spec, TextAlign, TextOpts, Ui};

use super::lucide::{self, Icon};
use super::view::{self, BarData, Msg};

/// Above the ids of the app list and the shortcuts.
const FIRST_IMAGE: u32 = 0xC000_0000;
/// The old popup: 200 px wide, five 36 px cells a row, 18 px pictures.
const CELL: f32 = 36.0;
const COLUMNS: usize = 5;
const PAD: f32 = 6.0;
const SIDE: f32 = 10.0;
const ICON: f32 = 18.0;
const EMPTY_H: f32 = 36.0;
/// More rows than this do not fit a short screen: the popup gets wider instead.
const MAX_ROWS: usize = 8;

/// Our own menu under the icons: a line, the program's name, the rows.
const TITLE_Y: f32 = 13.0;
const TITLE_H: f32 = 20.0;
const ROW_H: f32 = 31.0;
const ROW_GAP: f32 = 2.0;
const ROWS_Y: f32 = TITLE_Y + TITLE_H + 2.0;
/// Room for the longest row in Ukrainian.
const MENU_W: f32 = 244.0;
const MENU_H: f32 = ROWS_Y + 3.0 * ROW_H + 2.0 * ROW_GAP;

fn columns(count: usize) -> usize {
    count.div_ceil(MAX_ROWS).max(COLUMNS)
}

fn grid_h(count: usize) -> f32 {
    let rows = count.div_ceil(columns(count));
    if rows == 0 {
        EMPTY_H
    } else {
        rows as f32 * CELL
    }
}

/// Card size for `count` icons, with our own menu or without, DIPs.
pub fn size_dip(count: usize, menu: bool) -> (i32, i32) {
    let width = columns(count) as f32 * CELL + 2.0 * SIDE;
    let (width, menu) = if menu { (width.max(MENU_W), MENU_H) } else { (width, 0.0) };
    (width as i32, (grid_h(count) + menu + 2.0 * PAD) as i32)
}

/// A rectangle of a surface at `origin` in screen pixels.
pub fn to_px(r: Rect, origin: (i32, i32), scale: f32) -> Px {
    let px = |v: f32| (v * scale).round() as i32;
    Px::new(origin.0 + px(r.x), origin.1 + px(r.y), origin.0 + px(r.right()), origin.1 + px(r.bottom()))
}

/// The middle of the bar, one icon long.
pub fn middle(bar: Px, vertical: bool) -> Px {
    if vertical {
        let y = (bar.top + bar.bottom) / 2;
        Px::new(bar.left, y - 16, bar.right, y + 16)
    } else {
        let x = (bar.left + bar.right) / 2;
        Px::new(x - 16, bar.top, x + 16, bar.bottom)
    }
}

#[derive(Clone, Debug)]
pub struct TrayButton {
    pub id: String,
    pub name: String,
    pub exe: String,
    pub icon: Option<ImageId>,
}

/// The program whose own menu did not come.
#[derive(Clone, Debug)]
pub struct TrayMenu {
    pub id: String,
    pub name: String,
    pub exe: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Open,
    Reveal,
    Quit,
}

impl TrayMenu {
    pub fn run(&self, action: MenuAction) {
        let done = match action {
            MenuAction::Open => echo_platform::tray::open_program(&self.exe),
            MenuAction::Reveal => echo_platform::launcher::reveal(&self.exe).map_err(|e| e.to_string()),
            MenuAction::Quit => echo_platform::tray::quit_program(&self.exe),
        };
        if let Err(e) = done {
            echo_platform::warn!("tray menu, {action:?}: {e}");
        }
    }
}

pub struct BarTray {
    host: TrayHost,
    events: mpsc::Receiver<TrayEvent>,
    images: super::app_icons::Held,
    next: u32,
    fallback: Cell<Px>,
}

impl BarTray {
    pub fn start() -> Option<BarTray> {
        // The scale is that of the monitor the icon is on, which the host finds by itself.
        let clicks_file = paths::data_dir_from_env().map(|d| d.join(paths::TRAY_CLICKS_FILE));
        let config = TrayConfig { clicks_file, ..Default::default() };
        let host = TrayHost::start(config).map_err(|e| echo_platform::warn!("tray: {e}")).ok()?;
        let events = host.subscribe();
        Some(BarTray { host, events, images: Default::default(), next: FIRST_IMAGE, fallback: Cell::default() })
    }

    /// Gives the notification area back to Explorer.
    pub fn stop(mut self, data: &mut BarData) {
        self.images.update(&mut data.images, Vec::new(), &mut self.next);
        data.tray.clear();
        data.tray_menu = None;
    }

    pub fn changed(&self) -> bool {
        self.events.try_iter().count() > 0
    }

    /// The popup opened: make sure we are the tray and the list is current.
    pub fn reopen(&mut self, data: &mut BarData) {
        self.host.refresh();
        data.tray_menu = None;
        self.refresh(data);
    }

    /// Replaces the buttons and their images; an unchanged picture keeps its id.
    pub fn refresh(&mut self, data: &mut BarData) {
        let mut icons = self.host.icons();
        let pictures = icons.iter_mut().map(|i| i.icon.take()).collect();
        let ids = self.images.update(&mut data.images, pictures, &mut self.next);
        data.tray = icons
            .into_iter()
            .zip(ids)
            .map(|(icon, image)| TrayButton { id: icon.id, name: icon.name, exe: icon.exe_path, icon: image })
            .collect();
    }

    /// Where programs are told their icon is when none was clicked lately, screen pixels.
    pub fn set_fallback(&self, at: Px) {
        if self.fallback.replace(at) != at {
            self.host.set_fallback_anchor(Some(at));
        }
    }

    /// A tray program's own menu is up, or about to be.
    pub fn menu_open(&self) -> bool {
        self.host.is_menu_or_popup_active()
    }

    /// Whether the screen pixel is on such a menu.
    pub fn on_popup(&self, x: i32, y: i32) -> bool {
        self.host.on_popup(x, y)
    }

    /// Forwards a click to the program that owns the icon at `at` (screen pixels). When it does
    /// not answer, a left click shows or starts the program and a right one returns our own menu.
    pub fn click(&self, button: &TrayButton, at: Px, right: bool) -> Option<TrayMenu> {
        let kind = if right { TrayClick::Right } else { TrayClick::Left };
        let failed = self.host.click(&button.id, at, kind).err()?;
        echo_platform::warn!("tray click: {failed}");
        let menu = TrayMenu { id: button.id.clone(), name: button.name.clone(), exe: button.exe.clone() };
        if right {
            return Some(menu);
        }
        menu.run(MenuAction::Open);
        None
    }
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    if let Some(menu) = &data.tray_menu {
        own_menu(ui, menu, Rect::new(r.x, r.y + PAD + grid_h(data.tray.len()), r.w, MENU_H));
    }
    if data.tray.is_empty() {
        let at = Rect::new(r.x + PAD, r.y + PAD, r.w - 2.0 * PAD, EMPTY_H);
        view::label(ui, tr("No tray apps"), at, false);
        return;
    }
    let columns = columns(data.tray.len());
    let left = r.x + SIDE;
    for (i, b) in data.tray.iter().enumerate() {
        let at = Rect::new(left + (i % columns) as f32 * CELL, r.y + PAD + (i / columns) as f32 * CELL, CELL, CELL);
        let id = ui.make_id(&("tray-item", i));
        let mut spec = Spec::clickable(Role::Button, b.name.as_str(), Msg::Tray(i));
        spec.tooltip = Some(b.name.clone());
        let response = ui.widget(id, at, spec);
        let chosen = data.tray_menu.as_ref().is_some_and(|m| m.id == b.id);
        if response.hovered || response.pressed || chosen {
            ui.fill(at, t.radius_md, if response.pressed { t.surface_pressed } else { t.accent_bg });
        }
        let picture = Rect::new(at.x + (CELL - ICON) / 2.0, at.y + (CELL - ICON) / 2.0, ICON, ICON);
        match b.icon {
            Some(image) => ui.image(image, picture),
            None => {
                ui.fill(picture, 4.0, t.accent_bg);
                view::label(ui, &b.name.chars().take(1).collect::<String>().to_uppercase(), at, true);
            }
        }
    }
}

fn own_menu(ui: &mut Ui<Msg>, menu: &TrayMenu, r: Rect) {
    let t = ui.theme();
    let opts = TextOpts { align: TextAlign::Start, ellipsis: true };
    let row_x = r.x + 8.0;
    let row_w = r.w - 16.0;
    ui.fill(Rect::new(row_x, r.y + 6.0, row_w, 1.0), 0.0, t.line);
    let title = Rect::new(row_x + 8.0, r.y + TITLE_Y, row_w - 16.0, TITLE_H);
    ui.draw_text(&menu.name, title, &t.font_caption, t.text_faint, opts);
    let rows = [
        (MenuAction::Open, Icon::ExternalLink, tr("Open")),
        (MenuAction::Reveal, Icon::FolderOpen, tr("Open file location")),
        (MenuAction::Quit, Icon::Power, tr("Quit app")),
    ];
    for (i, (action, icon, name)) in rows.into_iter().enumerate() {
        let row = Rect::new(row_x, r.y + ROWS_Y + i as f32 * (ROW_H + ROW_GAP), row_w, ROW_H);
        let id = ui.make_id(&("tray-menu", i));
        let state = ui.widget(id, row, Spec::clickable(Role::MenuItem, name, Msg::TrayMenu(action)));
        let quit = action == MenuAction::Quit;
        if state.hovered || state.pressed || state.focus_visible {
            ui.fill(row, t.radius_md, if quit { t.danger_bg } else { t.hover });
        }
        let ink = if quit { t.danger } else { t.text };
        lucide::draw(ui, icon, Rect::new(row.x + 8.0, row.y, 14.0, row.h), 14.0, ink);
        ui.draw_text(name, Rect::new(row.x + 30.0, row.y, row.w - 36.0, row.h), &t.font_body, ink, opts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};

    #[test]
    fn popup_grows_with_the_icons_and_holds_them_all() {
        assert_eq!(size_dip(0, false), (200, 48));
        assert_eq!(size_dip(1, false), (200, 48));
        assert_eq!(size_dip(5, false), (200, 48));
        assert_eq!(size_dip(6, false), (200, 84));
        assert_eq!(size_dip(40, false), (200, 300));
        assert_eq!(size_dip(41, false), (236, 264));
        assert_eq!(paint(60, false).0.len(), 60);
    }

    fn paint(count: usize, menu: bool) -> (Vec<(Msg, Rect)>, Vec<DrawOp>) {
        let button = |i| TrayButton { id: format!("{i}"), name: format!("app {i}"), exe: String::new(), icon: None };
        let mut data = BarData { tray: (0..count).map(button).collect(), ..BarData::default() };
        data.tray_menu = menu.then(|| TrayMenu { id: "0".into(), name: "app 0".into(), exe: String::new() });
        let (w, h) = size_dip(count, menu);
        let r = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], r, |ui| panel(ui, &data, r));
        let hits = session.frame().hits.iter().filter_map(|h| Some((h.action.clone()?, h.rect))).collect::<Vec<_>>();
        assert!(hits.iter().all(|(_, at)| at.x >= 0.0 && at.right() <= r.w && at.bottom() <= r.h), "{hits:?}");
        (hits, canvas.ops)
    }

    #[test]
    fn our_menu_offers_open_reveal_and_quit_below_the_icons() {
        let (hits, _) = paint(7, true);
        let icons = hits.iter().filter(|h| matches!(h.0, Msg::Tray(_))).map(|h| h.1.bottom()).fold(0.0, f32::max);
        let rows: Vec<_> = hits.iter().filter(|h| matches!(h.0, Msg::TrayMenu(_))).collect();
        let actions: Vec<_> = rows.iter().map(|h| h.0.clone()).collect();
        assert_eq!(actions, [MenuAction::Open, MenuAction::Reveal, MenuAction::Quit].map(Msg::TrayMenu));
        assert!(rows.iter().all(|h| h.1.y > icons));
        assert!(paint(7, false).0.iter().all(|h| matches!(h.0, Msg::Tray(_))));
    }

    #[test]
    fn an_icon_without_a_picture_shows_its_first_letter() {
        let (_, ops) = paint(1, false);
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Text { text, .. } if text == "A")), "{ops:?}");
    }

    #[test]
    fn anchors_are_screen_pixels() {
        let bar = Px::new(-1920, 1000, 0, 1064);
        assert_eq!(to_px(Rect::new(10.0, 20.0, 36.0, 36.0), (-1920, 100), 1.5), Px::new(-1905, 130, -1851, 184));
        assert_eq!(middle(bar, false), Px::new(-976, 1000, -944, 1064));
        assert_eq!(middle(Px::new(0, 0, 60, 1000), true), Px::new(0, 484, 60, 516));
    }
}
