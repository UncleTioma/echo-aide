//! The options of a widget in edit mode (right click): its group's position, even spacing, the
//! space before its card and the capsule. Drawn over the gallery, which stays.

use echo_core::{
    bar_edit::{
        catalog,
        edit::{EditMsg, EditState},
        group,
    },
    i18n::{tr, tr_in},
    music_player::hides_idle,
};
use echo_ui::{Rect, Role, Spec, TextAlign, TextOpts, TextStyle, Ui};

use super::lucide::{self, Icon};
use super::view::{BarData, Msg};

const WIDTH: f32 = 250.0;
const ROW: f32 = 28.0;
const TITLE: f32 = 24.0;
const PAD: f32 = 6.0;

enum Line {
    Title(String),
    /// Name, whether it is the current choice, what it does.
    Item(&'static str, Option<bool>, EditMsg),
    Separator,
    /// Takes the widget or the group off the bar.
    Remove(&'static str, EditMsg),
}

const SEPARATOR: f32 = 9.0;
/// Segoe Fluent "Delete".
pub const BIN: char = '\u{E74D}';

fn lines(data: &BarData, id: &str, group_menu: bool, info: group::Info) -> Vec<Line> {
    let vertical = matches!(data.layout.dock.as_str(), "left" | "right");
    let name = catalog::widget(id).map_or(id, |w| w.title());
    let places = [
        (0.0, if vertical { tr("Top edge") } else { tr("Left edge") }),
        (0.5, tr("Center")),
        (1.0, if vertical { tr("Bottom edge") } else { tr("Right edge") }),
    ];
    let same = |a: f64| (a - info.at).abs() < 1e-4;
    let position = if places.iter().any(|p| same(p.0)) {
        tr("Group position").to_string()
    } else {
        format!("{}: {:.0}%", tr("Group position"), info.at * 100.0)
    };
    let mut out = vec![Line::Title(name.to_string()), Line::Title(position)];
    for (at, label) in places {
        out.push(Line::Item(label, Some(same(at)), EditMsg::GroupAt(id.into(), at)));
    }
    if info.groups >= 2 {
        out.push(Line::Item(tr("Distribute groups evenly"), None, EditMsg::Distribute(id.into())));
    }
    if let Some(offset) = info.offset {
        out.push(Line::Title(tr("Offset").to_string()));
        for (px, label) in [(0, tr("No offset")), (12, tr("Small")), (32, tr_in("size", "Medium")), (96, tr("Large"))] {
            out.push(Line::Item(label, Some(offset == px), EditMsg::Offset(id.into(), px)));
        }
    }
    if info.joined {
        out.push(Line::Item(tr("Separate from previous"), None, EditMsg::ToggleJoin(id.into())));
    } else if info.can_join {
        out.push(Line::Item(tr("Join with previous"), None, EditMsg::ToggleJoin(id.into())));
    }
    if id == "music" && !group_menu {
        let hides = hides_idle(&data.layout);
        out.push(Line::Title(tr("Music player").to_string()));
        out.push(Line::Item(tr("Hide when nothing is playing"), Some(hides), EditMsg::HideIdleMusic(!hides)));
        out.push(Line::Item(tr("Choose player…"), None, EditMsg::ChoosePlayer));
    }
    let remove = match () {
        () if group_menu => Some((tr("Remove group from bar"), EditMsg::RemoveGroup(id.into()))),
        () if id != "echo" => Some((tr("Remove from bar"), EditMsg::Remove(id.into()))),
        () => None,
    };
    if let Some((label, msg)) = remove {
        out.extend([Line::Separator, Line::Remove(label, msg)]);
    }
    out.push(Line::Item(tr("Close"), None, EditMsg::CloseMenu));
    out
}

/// Whether the menu is on screen: it covers the gallery's list, which then must not be a layer.
pub fn open(data: &BarData, edit: &EditState) -> bool {
    edit.menu.as_ref().is_some_and(|(id, _)| group::info(&data.layout, id).is_some())
}

/// Draws the menu over the gallery panel `r`, at the widget's place along the bar.
pub fn draw(ui: &mut Ui<Msg>, data: &BarData, edit: &EditState, r: Rect) {
    let Some((id, along)) = &edit.menu else { return };
    let Some(info) = group::info(&data.layout, id) else { return };
    let t = ui.theme();
    // A click anywhere else closes it and reaches nothing below.
    let back = ui.make_id("menu-back");
    ui.widget(back, r, Spec::clickable(Role::Button, tr("Close menu"), Msg::Edit(EditMsg::CloseMenu)));

    let lines = lines(data, id, edit.menu_group, info);
    let tall = |l: &Line| match l {
        Line::Title(_) => TITLE,
        Line::Separator => SEPARATOR,
        _ => ROW,
    };
    let height = 2.0 * PAD + lines.iter().map(tall).sum::<f32>();
    let fit = |v: f32, low: f32, high: f32| v.clamp(low, high.max(low));
    let x = fit(r.x + along * r.w - WIDTH / 2.0, r.x + 8.0, r.right() - WIDTH - 8.0);
    let y = fit(r.y + along * r.h - height / 2.0, r.y + 8.0, r.bottom() - height - 8.0);
    let card = match data.layout.dock.as_str() {
        "top" => Rect::new(x, r.y + 8.0, WIDTH, height),
        "left" => Rect::new(r.x + 8.0, y, WIDTH, height),
        "right" => Rect::new(r.right() - WIDTH - 8.0, y, WIDTH, height),
        _ => Rect::new(x, fit(r.bottom() - height - 8.0, r.y + 8.0, r.bottom()), WIDTH, height),
    };
    ui.block(card, tr("Group options"));
    ui.fill(card, 12.0, t.popup_solid);
    ui.stroke(card, 12.0, 1.0, t.accent_line);
    let mut top = card.y + PAD;
    let put = |ui: &mut Ui<Msg>, s: &str, at: Rect, size: f32, weight: u16, color| {
        let opts = TextOpts { align: TextAlign::Start, ellipsis: true };
        ui.draw_text(s, at, &TextStyle::new(size, weight), color, opts);
    };
    for (i, line) in lines.into_iter().enumerate() {
        match line {
            Line::Title(s) => {
                let at = Rect::new(card.x + 14.0, top, card.w - 24.0, TITLE);
                put(ui, &s, at, 11.0, 600, t.text_dim);
                top += TITLE;
            }
            Line::Separator => {
                ui.fill(Rect::new(card.x + 14.0, top + SEPARATOR / 2.0, card.w - 28.0, 1.0), 0.0, t.line);
                top += SEPARATOR;
            }
            Line::Item(label, checked, msg) => {
                let row = Rect::new(card.x + PAD, top, card.w - 2.0 * PAD, ROW);
                item(ui, i, row, label, checked, msg);
                if checked == Some(true) {
                    lucide::draw(ui, Icon::Check, Rect::new(row.x + 6.0, row.y, 14.0, row.h), 14.0, t.accent);
                }
                put(ui, label, Rect::new(row.x + 28.0, row.y, row.w - 34.0, row.h), 13.0, 400, t.text);
                top += ROW;
            }
            Line::Remove(label, msg) => {
                let row = Rect::new(card.x + PAD, top, card.w - 2.0 * PAD, ROW);
                item(ui, i, row, label, None, msg);
                ui.glyph(BIN, Rect::new(row.x + 6.0, row.y, 14.0, row.h), t.danger);
                put(ui, label, Rect::new(row.x + 28.0, row.y, row.w - 34.0, row.h), 13.0, 400, t.danger);
                top += ROW;
            }
        }
    }
}

/// The clickable row under an item's text.
fn item(ui: &mut Ui<Msg>, key: usize, row: Rect, name: &str, checked: Option<bool>, msg: EditMsg) {
    let t = ui.theme();
    ui.with_id(&key, |ui| {
        let id = ui.make_id("item");
        let mut spec = Spec::clickable(Role::MenuItem, name, Msg::Edit(msg));
        spec.checked = checked;
        let state = ui.widget(id, row, spec);
        if state.hovered || state.pressed || state.focus_visible {
            ui.fill(row, 6.0, t.hover);
        }
    });
}

#[cfg(test)]
mod tests {
    use echo_core::settings::{BarEntry, BarLayout};

    use super::*;

    fn data() -> BarData {
        let entry = |id: &str, at: Option<f64>, joined| BarEntry {
            id: id.into(),
            r#type: "widget".into(),
            at,
            joined,
            ..BarEntry::default()
        };
        BarData {
            layout: BarLayout {
                entries: vec![
                    entry("clock", Some(0.0), false),
                    entry("cpu", Some(0.5), false),
                    entry("ram", None, true),
                    entry("echo", Some(1.0), false),
                ],
                ..BarLayout::default()
            },
            ..BarData::default()
        }
    }

    /// The removal item of a menu, checked to stand apart and last before Close.
    fn removal(id: &str, group_menu: bool) -> Option<(&'static str, EditMsg)> {
        let data = data();
        let lines = lines(&data, id, group_menu, group::info(&data.layout, id).expect("a widget"));
        assert!(matches!(lines.last(), Some(Line::Item(_, None, EditMsg::CloseMenu))));
        match &lines[lines.len() - 3..lines.len() - 1] {
            [Line::Separator, Line::Remove(label, msg)] => Some((label, msg.clone())),
            _ => {
                assert!(!lines.iter().any(|l| matches!(l, Line::Remove(..))));
                None
            }
        }
    }

    #[test]
    fn every_widget_but_the_pill_can_be_removed_by_itself() {
        for id in ["clock", "cpu", "ram"] {
            assert_eq!(removal(id, false), Some(("Remove from bar", EditMsg::Remove(id.into()))));
        }
        assert_eq!(removal("echo", false), None);
    }

    #[test]
    fn the_grip_removes_the_group() {
        assert_eq!(removal("cpu", true), Some(("Remove group from bar", EditMsg::RemoveGroup("cpu".into()))));
    }

    #[test]
    fn the_music_widget_has_its_own_options() {
        let mut data = data();
        data.layout.entries[0].id = "music".into();
        for hides in [false, true] {
            echo_core::music_player::set_hides_idle(&mut data.layout, hides);
            let info = group::info(&data.layout, "music").expect("a widget");
            let lines = lines(&data, "music", false, info);
            let hide = |l: &Line| matches!(l, Line::Item(_, Some(on), EditMsg::HideIdleMusic(to)) if *on == hides && *to != hides);
            assert!(lines.iter().any(hide));
            assert!(lines.iter().any(|l| matches!(l, Line::Item(_, None, EditMsg::ChoosePlayer))));
        }
        assert_eq!(removal("clock", false), Some(("Remove from bar", EditMsg::Remove("clock".into()))));
    }
}
