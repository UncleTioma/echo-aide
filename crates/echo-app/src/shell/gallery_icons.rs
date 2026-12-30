//! Outline icons of the gallery's categories, on the same 24-unit grid as `lucide`.

use echo_ui::{Color, Point, Rect, Ui};

use super::lucide::{self, Icon};
use super::view::Msg;

#[derive(Clone, Copy)]
pub enum Mark {
    Clock,
    Sparkles,
    Folder,
    Sliders,
    Wifi,
    Music,
    Wrench,
    CloudSun,
    Help,
    Search,
}

/// One mark per widget family, in catalog order.
pub const FAMILY: [Mark; 8] =
    [Mark::Clock, Mark::Sparkles, Mark::Folder, Mark::Sliders, Mark::Wifi, Mark::Music, Mark::Wrench, Mark::CloudSun];

pub fn draw(ui: &mut Ui<Msg>, mark: Mark, r: Rect, size: f32, color: Color) {
    let k = size / 24.0;
    let (x, y) = (r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0);
    let at = |p: (f32, f32)| Point::new(x + p.0 * k, y + p.1 * k);
    let path = |ui: &mut Ui<Msg>, points: &[(f32, f32)]| {
        for pair in points.windows(2) {
            ui.line(at(pair[0]), at(pair[1]), 1.9 * k, color);
        }
    };
    let arc = |ui: &mut Ui<Msg>, c: (f32, f32), radius: f32, start: f32, sweep: f32| {
        ui.arc(at(c), radius * k, start, sweep, 1.9 * k, color);
    };
    match mark {
        Mark::Clock => {
            arc(ui, (12.0, 12.0), 10.0, 0.0, 360.0);
            path(ui, &[(12.0, 6.0), (12.0, 12.0), (16.0, 14.0)]);
        }
        Mark::Sparkles => lucide::draw(ui, Icon::Sparkles, r, size, color),
        Mark::Wifi => lucide::draw(ui, Icon::Wifi, r, size, color),
        Mark::Search => lucide::draw(ui, Icon::Search, r, size, color),
        Mark::Folder => {
            path(ui, &[(3.0, 19.0), (3.0, 5.0), (9.0, 5.0), (11.0, 8.0), (19.0, 8.0), (19.0, 11.0)]);
            path(ui, &[(3.0, 19.0), (7.0, 11.0), (22.0, 11.0), (19.0, 19.0), (3.0, 19.0)]);
        }
        Mark::Sliders => {
            path(ui, &[(4.0, 7.0), (13.0, 7.0)]);
            path(ui, &[(11.0, 17.0), (20.0, 17.0)]);
            arc(ui, (17.0, 7.0), 3.0, 0.0, 360.0);
            arc(ui, (7.0, 17.0), 3.0, 0.0, 360.0);
        }
        Mark::Music => {
            path(ui, &[(12.0, 18.0), (12.0, 3.0), (18.0, 7.0)]);
            arc(ui, (8.0, 18.0), 4.0, 0.0, 360.0);
        }
        Mark::Wrench => {
            arc(ui, (16.0, 8.0), 5.5, 0.0, 270.0);
            path(ui, &[(12.0, 12.0), (4.0, 20.0)]);
            path(ui, &[(16.0, 2.5), (15.0, 9.0), (21.5, 8.0)]);
        }
        Mark::CloudSun => {
            arc(ui, (14.0, 9.0), 3.5, -130.0, 180.0);
            path(ui, &[(14.0, 2.0), (14.0, 3.5)]);
            path(ui, &[(20.0, 9.0), (21.5, 9.0)]);
            path(ui, &[(19.0, 4.0), (18.0, 5.0)]);
            arc(ui, (9.0, 16.0), 4.5, 110.0, 230.0);
            arc(ui, (15.0, 17.0), 3.5, -90.0, 180.0);
            path(ui, &[(7.5, 20.5), (15.0, 20.5)]);
        }
        Mark::Help => {
            arc(ui, (12.0, 12.0), 10.0, 0.0, 360.0);
            arc(ui, (12.0, 9.5), 3.0, -170.0, 260.0);
            path(ui, &[(12.0, 12.5), (12.0, 14.0)]);
            path(ui, &[(12.0, 17.0), (12.2, 17.0)]);
        }
    }
}
