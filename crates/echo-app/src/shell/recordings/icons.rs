//! Small line icons of the recordings panel, on a 16x16 grid.

use echo_ui::{Color, Point, Rect, Ui};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Play,
    Pause,
    Mic,
    Monitor,
    Copy,
    Dots,
    Pencil,
    Export,
    File,
    Folder,
    Trash,
    Refresh,
    Cross,
    Alert,
}

pub(super) fn draw<A: Clone>(ui: &mut Ui<'_, A>, icon: Icon, c: Point, size: f32, color: Color) {
    let k = size / 16.0;
    let w = 1.35 * k;
    let at = |x: f32, y: f32| Point::new(c.x + (x - 8.0) * k, c.y + (y - 8.0) * k);
    let path = |ui: &mut Ui<'_, A>, points: &[(f32, f32)]| {
        for p in points.windows(2) {
            ui.line(at(p[0].0, p[0].1), at(p[1].0, p[1].1), w, color);
        }
    };
    let block = |ui: &mut Ui<'_, A>, x: f32, y: f32, bw: f32, bh: f32, r: f32| {
        let p = at(x, y);
        ui.fill(Rect::new(p.x, p.y, bw * k, bh * k), r * k, color);
    };
    let frame = |ui: &mut Ui<'_, A>, x: f32, y: f32, bw: f32, bh: f32, r: f32| {
        let p = at(x, y);
        ui.stroke(Rect::new(p.x, p.y, bw * k, bh * k), r * k, w, color);
    };
    match icon {
        // Path data is on a 24x24 grid: the points (4.5, 3), (13, 8) and (4.5, 13) of ours.
        Icon::Play => {
            let p = at(0.0, 0.0);
            ui.path("M6.75 4.5L19.5 12L6.75 19.5Z", Rect::new(p.x, p.y, size, size), color);
        }
        Icon::Pause => {
            block(ui, 4.0, 3.0, 2.8, 10.0, 1.0);
            block(ui, 9.2, 3.0, 2.8, 10.0, 1.0);
        }
        Icon::Mic => {
            frame(ui, 5.8, 1.0, 4.4, 9.0, 2.2);
            ui.arc(at(8.0, 7.5), 5.0 * k, 0.0, 180.0, w, color);
            path(ui, &[(8.0, 12.5), (8.0, 15.0)]);
        }
        Icon::Monitor => {
            frame(ui, 1.5, 2.5, 13.0, 9.0, 1.5);
            path(ui, &[(5.5, 14.0), (10.5, 14.0)]);
            path(ui, &[(8.0, 11.5), (8.0, 14.0)]);
        }
        Icon::Copy => {
            frame(ui, 5.5, 5.5, 8.5, 8.5, 1.5);
            path(ui, &[(2.5, 10.5), (2.0, 10.0), (2.0, 2.0), (10.0, 2.0), (10.5, 2.5)]);
        }
        Icon::Dots => {
            for x in [3.0, 8.0, 13.0] {
                block(ui, x - 1.3, 6.7, 2.6, 2.6, 1.3);
            }
        }
        Icon::Pencil => {
            path(ui, &[(10.8, 2.2), (13.8, 5.2), (5.5, 13.5), (2.2, 13.8), (2.5, 10.5), (10.8, 2.2)]);
        }
        Icon::Export => {
            path(ui, &[(8.0, 10.0), (8.0, 2.0)]);
            path(ui, &[(5.0, 5.0), (8.0, 2.0), (11.0, 5.0)]);
            path(ui, &[(2.5, 9.5), (2.5, 13.5), (13.5, 13.5), (13.5, 9.5)]);
        }
        Icon::File => {
            path(ui, &[(9.5, 1.5), (3.5, 1.5), (3.5, 14.5), (12.5, 14.5), (12.5, 4.5), (9.5, 1.5)]);
            path(ui, &[(5.8, 8.0), (10.2, 8.0)]);
            path(ui, &[(5.8, 11.0), (10.2, 11.0)]);
        }
        Icon::Folder => {
            path(ui, &[(2.0, 13.0), (2.0, 3.0), (6.0, 3.0), (7.5, 5.0), (14.0, 5.0), (14.0, 13.0), (2.0, 13.0)]);
        }
        Icon::Trash => {
            path(ui, &[(2.5, 4.0), (13.5, 4.0)]);
            path(ui, &[(6.0, 4.0), (6.0, 2.0), (10.0, 2.0), (10.0, 4.0)]);
            path(ui, &[(4.0, 4.0), (4.8, 14.0), (11.2, 14.0), (12.0, 4.0)]);
        }
        Icon::Refresh => {
            ui.arc(c, 5.4 * k, 35.0, 290.0, w, color);
            path(ui, &[(11.0, 2.5), (13.5, 5.0), (10.5, 6.0)]);
        }
        Icon::Cross => {
            path(ui, &[(4.0, 4.0), (12.0, 12.0)]);
            path(ui, &[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Alert => {
            path(ui, &[(8.0, 2.0), (14.8, 13.8), (1.2, 13.8), (8.0, 2.0)]);
            path(ui, &[(8.0, 6.5), (8.0, 9.8)]);
            path(ui, &[(8.0, 11.6), (8.0, 12.2)]);
        }
    }
}
