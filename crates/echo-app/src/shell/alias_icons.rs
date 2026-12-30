//! Vector icons for aliases, workflows and step editors on a 24x24 grid.

use echo_core::workflows::StepType;
use echo_ui::{Color, Point, Rect, Ui};

use super::lucide::{self, Icon};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiIcon {
    ArrowLeft,
    ArrowUp,
    ArrowDown,
    Pencil,
    Trash,
    Close,
    ChevronDown,
    FolderSearch,
}

struct Pen<'u, 'a, M> {
    ui: &'u mut Ui<'a, M>,
    x: f32,
    y: f32,
    k: f32,
    color: Color,
}

impl<M: Clone> Pen<'_, '_, M> {
    fn at(&self, p: (f32, f32)) -> Point {
        Point::new(self.x + p.0 * self.k, self.y + p.1 * self.k)
    }

    fn path(&mut self, points: &[(f32, f32)]) {
        for pair in points.windows(2) {
            let (a, b) = (self.at(pair[0]), self.at(pair[1]));
            self.ui.line(a, b, 1.9 * self.k, self.color);
        }
    }

    fn closed(&mut self, points: &[(f32, f32)]) {
        self.path(points);
        if let (Some(&a), Some(&b)) = (points.last(), points.first()) {
            self.path(&[a, b]);
        }
    }

    fn arc(&mut self, center: (f32, f32), r: f32, start: f32, sweep: f32) {
        let c = self.at(center);
        self.ui.arc(c, r * self.k, start, sweep, 1.9 * self.k, self.color);
    }

    fn circle(&mut self, center: (f32, f32), r: f32) {
        self.arc(center, r, 0.0, 360.0);
    }

    fn rrect(&mut self, (x, y, w, h): (f32, f32, f32, f32), radius: f32) {
        let p = self.at((x, y));
        let r = Rect::new(p.x, p.y, w * self.k, h * self.k);
        self.ui.stroke(r, radius * self.k, 1.9 * self.k, self.color);
    }
}

fn pen<'u, 'a, M: Clone>(ui: &'u mut Ui<'a, M>, r: Rect, size: f32, color: Color) -> Pen<'u, 'a, M> {
    let x = r.x + (r.w - size) / 2.0;
    let y = r.y + (r.h - size) / 2.0;
    Pen { ui, x, y, k: size / 24.0, color }
}

pub fn draw_ui<M: Clone>(ui: &mut Ui<'_, M>, icon: UiIcon, r: Rect, size: f32, color: Color) {
    let mut p = pen(ui, r, size, color);
    match icon {
        UiIcon::ArrowLeft => {
            p.path(&[(19.0, 12.0), (5.0, 12.0)]);
            p.path(&[(12.0, 19.0), (5.0, 12.0), (12.0, 5.0)]);
        }
        UiIcon::ArrowUp => {
            p.path(&[(12.0, 19.0), (12.0, 5.0)]);
            p.path(&[(5.0, 12.0), (12.0, 5.0), (19.0, 12.0)]);
        }
        UiIcon::ArrowDown => {
            p.path(&[(12.0, 5.0), (12.0, 19.0)]);
            p.path(&[(19.0, 12.0), (12.0, 19.0), (5.0, 12.0)]);
        }
        UiIcon::Pencil => {
            p.closed(&[(17.0, 3.0), (21.0, 7.0), (8.0, 20.0), (3.0, 21.0), (4.0, 16.0)]);
            p.path(&[(14.0, 6.0), (18.0, 10.0)]);
        }
        UiIcon::Trash => {
            p.path(&[(3.0, 6.0), (21.0, 6.0)]);
            p.path(&[(8.0, 6.0), (8.0, 4.0), (16.0, 4.0), (16.0, 6.0)]);
            p.path(&[(6.0, 6.0), (7.0, 20.0), (17.0, 20.0), (18.0, 6.0)]);
            p.path(&[(10.0, 11.0), (10.0, 16.0)]);
            p.path(&[(14.0, 11.0), (14.0, 16.0)]);
        }
        UiIcon::Close => {
            p.path(&[(18.0, 6.0), (6.0, 18.0)]);
            p.path(&[(6.0, 6.0), (18.0, 18.0)]);
        }
        UiIcon::ChevronDown => p.path(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        UiIcon::FolderSearch => {
            p.path(&[(3.0, 18.0), (3.0, 5.0), (9.0, 5.0), (11.0, 8.0), (20.0, 8.0), (20.0, 11.0)]);
            p.path(&[(3.0, 18.0), (12.0, 18.0)]);
            p.circle((17.0, 16.0), 3.0);
            p.path(&[(19.2, 18.2), (21.5, 20.5)]);
        }
    }
}

pub fn draw_step<M: Clone>(ui: &mut Ui<'_, M>, kind: &StepType, r: Rect, size: f32) {
    let color = match kind {
        StepType::App => Color::hex(0xfbbf24, 1.0),
        StepType::EchoCmd => Color::hex(0xfbbf24, 1.0),
        StepType::Folder => Color::hex(0xfacc15, 1.0),
        StepType::Speak => Color::hex(0xfb7185, 1.0),
        StepType::SysAction => Color::hex(0xa78bfa, 1.0),
        StepType::Confirm => Color::hex(0xf59e0b, 1.0),
        StepType::Url => Color::hex(0x34d399, 1.0),
        StepType::Project => Color::hex(0x22d3ee, 1.0),
        StepType::Command => Color::hex(0xfb923c, 1.0),
        StepType::Delay => Color::hex(0xc084fc, 1.0),
        StepType::Unknown(_) => ui.theme().text_dim,
    };
    let id = match kind {
        StepType::App => "layers",
        StepType::EchoCmd => "zap",
        StepType::Folder => "folder",
        StepType::Speak => "headphones",
        StepType::SysAction => "settings",
        StepType::Confirm => "shield",
        StepType::Url => "globe",
        StepType::Project => "git_branch",
        StepType::Command => "terminal",
        StepType::Delay => "clock",
        StepType::Unknown(_) => "zap",
    };
    draw_preset(ui, id, r, size, color);
}

pub fn draw_preset<M: Clone>(ui: &mut Ui<'_, M>, id: &str, r: Rect, size: f32, color: Color) {
    match id {
        "terminal" => {
            lucide::draw(ui, Icon::Terminal, r, size, color);
            return;
        }
        "search" => {
            lucide::draw(ui, Icon::Search, r, size, color);
            return;
        }
        "code" => {
            lucide::draw(ui, Icon::Code, r, size, color);
            return;
        }
        "lock" => {
            let mut p = pen(ui, r, size, color);
            p.rrect((5.0, 11.0, 14.0, 10.0), 2.0);
            p.arc((12.0, 11.0), 4.0, 180.0, 180.0);
            return;
        }
        "" | "zap" => {
            lucide::draw(ui, Icon::Zap, r, size, color);
            return;
        }
        _ => {}
    }
    let mut p = pen(ui, r, size, color);
    match id {
        "layers" => {
            p.closed(&[(12.0, 3.0), (21.0, 8.0), (12.0, 13.0), (3.0, 8.0)]);
            p.path(&[(3.0, 12.5), (12.0, 17.5), (21.0, 12.5)]);
            p.path(&[(3.0, 16.5), (12.0, 21.5), (21.0, 16.5)]);
        }
        "app_window" => {
            p.rrect((3.0, 4.0, 18.0, 16.0), 2.0);
            p.path(&[(3.0, 9.0), (21.0, 9.0)]);
            p.path(&[(8.0, 4.0), (8.0, 9.0)]);
        }
        "monitor" => {
            p.rrect((3.0, 4.0, 18.0, 12.0), 2.0);
            p.path(&[(12.0, 16.0), (12.0, 20.0)]);
            p.path(&[(8.0, 20.0), (16.0, 20.0)]);
        }
        "git_branch" => {
            p.circle((6.0, 6.0), 2.5);
            p.circle((18.0, 6.0), 2.5);
            p.circle((6.0, 18.0), 2.5);
            p.path(&[(6.0, 8.5), (6.0, 15.5)]);
            p.path(&[(18.0, 8.5), (18.0, 11.0), (12.0, 14.0), (6.0, 14.0)]);
        }
        "database" => {
            p.circle((12.0, 6.0), 6.0);
            p.path(&[(6.0, 6.0), (6.0, 18.0)]);
            p.path(&[(18.0, 6.0), (18.0, 18.0)]);
            p.arc((12.0, 12.0), 6.0, 0.0, 180.0);
            p.arc((12.0, 18.0), 6.0, 0.0, 180.0);
        }
        "wrench" => {
            p.arc((16.0, 8.0), 5.0, 0.0, 270.0);
            p.path(&[(12.5, 11.5), (4.5, 19.5)]);
        }
        "globe" => {
            p.circle((12.0, 12.0), 9.0);
            p.path(&[(3.0, 12.0), (21.0, 12.0)]);
            p.path(&[(12.0, 3.0), (12.0, 21.0)]);
            p.arc((12.0, 12.0), 5.0, 0.0, 360.0);
        }
        "cloud" => {
            p.arc((9.0, 15.0), 4.5, 90.0, 220.0);
            p.arc((15.0, 15.0), 4.0, -80.0, 180.0);
            p.path(&[(8.0, 19.0), (16.0, 19.0)]);
        }
        "bookmark" => {
            p.closed(&[(6.0, 4.0), (18.0, 4.0), (18.0, 20.0), (12.0, 15.0), (6.0, 20.0)]);
        }
        "folder" => {
            p.closed(&[(3.0, 6.0), (9.0, 6.0), (11.0, 9.0), (21.0, 9.0), (21.0, 19.0), (3.0, 19.0)]);
        }
        "file_text" => {
            p.closed(&[(6.0, 3.0), (14.0, 3.0), (18.0, 7.0), (18.0, 21.0), (6.0, 21.0)]);
            p.path(&[(9.0, 11.0), (15.0, 11.0)]);
            p.path(&[(9.0, 15.0), (15.0, 15.0)]);
        }
        "music" => {
            p.path(&[(9.0, 17.0), (9.0, 5.0), (19.0, 3.0), (19.0, 15.0)]);
            p.circle((6.5, 17.5), 2.5);
            p.circle((16.5, 15.5), 2.5);
        }
        "video" => {
            p.rrect((3.0, 6.0, 13.0, 12.0), 2.0);
            p.closed(&[(16.0, 10.0), (21.0, 7.0), (21.0, 17.0), (16.0, 14.0)]);
        }
        "image" => {
            p.rrect((3.0, 4.0, 18.0, 16.0), 2.0);
            p.circle((8.5, 9.0), 1.5);
            p.path(&[(5.0, 18.0), (10.0, 13.0), (14.0, 16.0), (17.0, 12.0), (20.0, 16.0)]);
        }
        "camera" => {
            p.rrect((3.0, 7.0, 18.0, 13.0), 2.0);
            p.path(&[(8.0, 7.0), (10.0, 4.0), (14.0, 4.0), (16.0, 7.0)]);
            p.circle((12.0, 13.5), 3.5);
        }
        "headphones" => {
            p.arc((12.0, 13.0), 8.0, 180.0, 180.0);
            p.rrect((3.0, 13.0, 4.0, 7.0), 1.5);
            p.rrect((17.0, 13.0, 4.0, 7.0), 1.5);
        }
        "mail" => {
            p.rrect((3.0, 5.0, 18.0, 14.0), 2.0);
            p.path(&[(3.0, 7.0), (12.0, 13.0), (21.0, 7.0)]);
        }
        "message" => {
            p.closed(&[(4.0, 5.0), (20.0, 5.0), (20.0, 16.0), (10.0, 16.0), (5.0, 20.0), (5.0, 16.0), (4.0, 16.0)]);
        }
        "bell" => {
            p.arc((12.0, 10.0), 6.0, 180.0, 180.0);
            p.path(&[(6.0, 10.0), (5.0, 16.0), (19.0, 16.0), (18.0, 10.0)]);
            p.arc((12.0, 17.5), 2.0, 0.0, 180.0);
        }
        "settings" => {
            p.circle((12.0, 12.0), 3.0);
            p.circle((12.0, 12.0), 7.5);
        }
        "power" => {
            p.path(&[(12.0, 3.0), (12.0, 11.0)]);
            p.arc((12.0, 13.0), 7.0, -50.0, 280.0);
        }
        "trash" => {
            p.path(&[(4.0, 6.0), (20.0, 6.0)]);
            p.path(&[(9.0, 6.0), (9.0, 4.0), (15.0, 4.0), (15.0, 6.0)]);
            p.path(&[(6.0, 6.0), (7.0, 20.0), (17.0, 20.0), (18.0, 6.0)]);
        }
        "calendar" => {
            p.rrect((3.0, 5.0, 18.0, 16.0), 2.0);
            p.path(&[(3.0, 10.0), (21.0, 10.0)]);
            p.path(&[(8.0, 3.0), (8.0, 6.0)]);
            p.path(&[(16.0, 3.0), (16.0, 6.0)]);
        }
        "note" => {
            p.closed(&[(4.0, 4.0), (20.0, 4.0), (20.0, 15.0), (15.0, 20.0), (4.0, 20.0)]);
            p.path(&[(15.0, 20.0), (15.0, 15.0), (20.0, 15.0)]);
        }
        "clock" => {
            p.circle((12.0, 12.0), 9.0);
            p.path(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)]);
        }
        "briefcase" => {
            p.rrect((3.0, 7.0, 18.0, 13.0), 2.0);
            p.path(&[(8.0, 7.0), (8.0, 4.0), (16.0, 4.0), (16.0, 7.0)]);
            p.path(&[(3.0, 13.0), (21.0, 13.0)]);
        }
        "gamepad" => {
            p.rrect((3.0, 7.0, 18.0, 11.0), 4.0);
            p.path(&[(7.0, 12.5), (10.0, 12.5)]);
            p.path(&[(8.5, 11.0), (8.5, 14.0)]);
            p.circle((15.5, 11.5), 1.0);
            p.circle((17.5, 13.5), 1.0);
        }
        "rocket" => {
            p.closed(&[(12.0, 3.0), (16.0, 9.0), (15.0, 16.0), (9.0, 16.0), (8.0, 9.0)]);
            p.path(&[(8.0, 13.0), (5.0, 17.0), (9.0, 16.0)]);
            p.path(&[(16.0, 13.0), (19.0, 17.0), (15.0, 16.0)]);
            p.path(&[(10.0, 19.0), (12.0, 21.0), (14.0, 19.0)]);
        }
        "sun" => {
            p.circle((12.0, 12.0), 4.0);
            for (dx, dy) in
                [(0.0, -8.0), (0.0, 8.0), (-8.0, 0.0), (8.0, 0.0), (-6.0, -6.0), (6.0, 6.0), (6.0, -6.0), (-6.0, 6.0)]
            {
                let a = (12.0 + dx * 0.72, 12.0 + dy * 0.72);
                let b = (12.0 + dx, 12.0 + dy);
                p.path(&[a, b]);
            }
        }
        "moon" => {
            p.arc((13.0, 12.0), 8.0, 60.0, 240.0);
            p.arc((16.0, 10.0), 5.5, 100.0, 160.0);
        }
        "star" => {
            p.closed(&[
                (12.0, 3.0),
                (14.8, 8.8),
                (21.0, 9.7),
                (16.5, 14.1),
                (17.5, 20.3),
                (12.0, 17.4),
                (6.5, 20.3),
                (7.5, 14.1),
                (3.0, 9.7),
                (9.2, 8.8),
            ]);
        }
        "heart" => {
            p.arc((8.5, 9.0), 4.0, 180.0, 180.0);
            p.arc((15.5, 9.0), 4.0, 180.0, 180.0);
            p.path(&[(4.5, 10.0), (12.0, 19.5), (19.5, 10.0)]);
        }
        "coffee" => {
            p.rrect((4.0, 8.0, 12.0, 11.0), 2.0);
            p.arc((16.0, 13.0), 3.0, -90.0, 180.0);
            p.path(&[(8.0, 4.0), (8.0, 6.0)]);
            p.path(&[(12.0, 4.0), (12.0, 6.0)]);
        }
        "home" => {
            p.path(&[(3.0, 11.0), (12.0, 4.0), (21.0, 11.0)]);
            p.closed(&[(5.0, 10.0), (19.0, 10.0), (19.0, 20.0), (5.0, 20.0)]);
            p.path(&[(10.0, 20.0), (10.0, 14.0), (14.0, 14.0), (14.0, 20.0)]);
        }
        "shield" => {
            p.closed(&[(12.0, 3.0), (19.0, 6.0), (19.0, 12.0), (12.0, 20.0), (5.0, 12.0), (5.0, 6.0)]);
        }
        _ => {
            lucide::draw(ui, Icon::Zap, r, size, color);
        }
    }
}
