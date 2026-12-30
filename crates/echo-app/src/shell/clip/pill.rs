//! The newest copy on the pill, and its larger preview while the pointer is there.

use echo_core::{
    clip::{card::What, Body, Entry, Kind, Place},
    i18n::{tr, tr_args},
};
use echo_gfx::Image;
use echo_platform::clip::{listen::now_ms, Which};
use echo_ui::{ButtonKind, ImageId, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, Ui};

use super::view::{self, kind_icon, Act};
use crate::shell::lucide::{self, Icon};
use crate::shell::view::{BarData, Msg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMsg {
    /// The popup, on this entry.
    Open,
    /// Pressed and moved: into another program.
    Drag,
    Act(Act),
}

pub struct BarCard {
    pub which: Which,
    pub entry: Entry,
    pub label: String,
    /// It flew here; until then the pill looks as usual.
    pub landed: bool,
    /// Ids are never used twice, so a new picture is always drawn.
    pub thumb: Option<(ImageId, Image)>,
    pub large: Option<(ImageId, Image)>,
    pub acts: Vec<(Act, &'static str)>,
    /// The time in a picture; a live card asks the clock.
    pub clock: Option<i64>,
}

fn label(entry: &Entry, what: What, which: Which) -> String {
    let title = entry.title();
    match (which, what) {
        (Which::Shelf, _) => tr_args("On the shelf: {name}", &[("name", &title)]),
        (_, What::Screenshot) => tr("Screenshot: drag it anywhere").into(),
        _ => title,
    }
}

impl BarCard {
    pub fn new(which: Which, entry: Entry, what: What) -> BarCard {
        // Pasting is for the window: here nobody chose where to.
        let skip =
            |a: Act| matches!(a, Act::Paste | Act::PastePlain | Act::Edit) || a == Act::Shelve && which == Which::Shelf;
        let acts =
            view::acts(&entry, false, which == Which::Shelf, false).into_iter().filter(|(a, _)| !skip(*a)).collect();
        BarCard {
            which,
            label: label(&entry, what, which),
            landed: false,
            entry,
            thumb: None,
            large: None,
            acts,
            clock: None,
        }
    }

    pub fn place(&self) -> Place {
        let id = |of: Which| (self.which == of).then_some(self.entry.id);
        Place { history: id(Which::History), shelf: id(Which::Shelf) }
    }

    pub fn icon(&self) -> Icon {
        let folder = matches!(&self.entry.body, Body::Files(files) if files.iter().all(|f| f.dir));
        kind_icon(self.entry.kind(), folder)
    }

    fn picture(&self) -> bool {
        self.entry.kind() == Kind::Image || self.large.is_some() || self.thumb.is_some()
    }
}

/// In place of what the pill usually shows.
pub fn draw(ui: &mut Ui<Msg>, r: Rect, card: &BarCard, compact: bool) {
    let t = ui.theme().clone();
    let radius = r.h.min(r.w) / 2.0;
    let id = ui.make_id("clip-card");
    let mut spec = Spec::clickable(Role::Button, card.label.clone(), Msg::Card(CardMsg::Open));
    spec.draggable = true;
    let hovered = ui.widget(id, r, spec).hovered;
    ui.fill(r, radius, if hovered { t.accent_line } else { t.accent_bg });
    ui.stroke(r, radius, 1.0, if hovered { t.accent_line_strong } else { t.accent_line });
    let small = (r.h - 12.0).min(32.0);
    let mark = if compact {
        Rect::new(r.x + (r.w - small) / 2.0, r.y + (r.h - small) / 2.0, small, small)
    } else {
        Rect::new(
            r.x + 12.0,
            r.y + (r.h - small) / 2.0,
            if card.thumb.is_some() { small * 1.3 } else { small * 0.8 },
            small,
        )
    };
    match (&card.thumb, card.entry.kind()) {
        (Some((id, image)), _) => {
            ui.clip(mark, 5.0, |ui| cover(ui, *id, image.size(), mark));
        }
        (None, Kind::Color(c)) => {
            ui.fill(Rect::new(mark.x, mark.center().y - 10.0, 20.0, 20.0), 10.0, echo_ui::Color::hex(c, 1.0))
        }
        _ => lucide::draw(ui, card.icon(), mark, 18.0, t.icon),
    }
    if !compact {
        let x = mark.right() + 8.0;
        let at = Rect::new(x, r.y, (r.right() - 10.0 - x).max(0.0), r.h);
        ui.draw_text(
            &card.label,
            at,
            &TextStyle::new(12.0, 500),
            t.text,
            TextOpts { align: TextAlign::Start, ellipsis: true },
        );
    }
}

/// Fills `area` with the middle of the picture.
fn cover(ui: &mut Ui<Msg>, id: ImageId, size: (u32, u32), area: Rect) {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let k = (area.w / w).max(area.h / h);
    let (w, h) = (w * k, h * k);
    ui.image(id, Rect::new(area.x + (area.w - w) / 2.0, area.y + (area.h - h) / 2.0, w, h));
}

const WIDTH: i32 = 348;
const PAD: f32 = 14.0;

fn rows(card: &BarCard) -> usize {
    card.acts.len().div_ceil(2)
}

pub fn panel_size(data: &BarData) -> (i32, i32) {
    let Some(card) = &data.clip_card else { return (WIDTH, 100) };
    let content = match &card.entry.body {
        _ if card.picture() => 236,
        Body::Files(files) => (files.len().min(8) as i32) * 22 + 64,
        Body::Text { .. } => 170,
        Body::Image { .. } => 236,
    };
    (WIDTH, content + rows(card) as i32 * 36 + 2 * PAD as i32 + 4)
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let Some(card) = &data.clip_card else { return };
    let r = r.inflate(-PAD);
    let buttons = rows(card) as f32 * 36.0;
    let area = Rect::new(r.x, r.y, r.w, r.h - buttons - 4.0);
    let shown = card.large.as_ref().or(card.thumb.as_ref()).map(|(id, i)| (*id, i.size()));
    let t = ui.theme();
    let shown_in = Rect::new(area.x, area.y, area.w, area.h - 26.0);
    ui.fill(shown_in, t.radius_md, t.fill);
    ui.clip(shown_in, t.radius_md, |ui| view::preview(ui, shown, &card.entry, shown_in));
    let at = Rect::new(area.x, area.bottom() - 20.0, area.w, 18.0);
    ui.draw_text(
        &view::caption(&card.entry, card.clock.unwrap_or_else(now_ms)),
        at,
        &t.font_caption,
        t.text_dim,
        TextOpts { align: TextAlign::Start, ellipsis: true },
    );
    let w = (r.w - 8.0) / 2.0;
    for (i, (act, name)) in card.acts.iter().enumerate() {
        let (col, line) = ((i % 2) as f32, (i / 2) as f32);
        let at = Rect::new(r.x + col * (w + 8.0), r.bottom() - buttons + 6.0 + line * 36.0, w, 30.0);
        ui.button_kind_at(at, name, ButtonKind::Secondary, Msg::Card(CardMsg::Act(*act)));
    }
}
