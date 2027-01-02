//! The update card: what is new in a release, and its installation. One view for the popup at the
//! pill and for the small window of an Echo without a bar.

use echo_core::{
    chat::feed::wrap_plain,
    i18n::{language, tr, tr_args, Language},
    settings_form::format_bytes_auto,
    update::{
        desk::{Status, Work},
        UpdateManifest,
    },
};
use echo_gfx::Gfx;
use echo_ui::{
    ButtonKind, Canvas, Color, Markdown, Point, RecordingCanvas, Rect, Role, ScrollModel, Spec, TextAlign, TextOpts,
    TextStyle, Theme, Ui,
};

use super::KeyOutcome;
use crate::shell::chat::{MeasureCanvas, Widths};
use crate::shell::updater;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const WIDTH: f32 = 420.0;
const PAD: f32 = 20.0;
const LOGO: f32 = 48.0;
const HEAD: f32 = PAD + LOGO + 16.0;
/// Longer notes scroll.
const NOTES_MAX: f32 = 280.0;
const NOTES_PAD: f32 = 14.0;
const LINE: f32 = 17.0;
const BUTTON: f32 = 34.0;
const FOOT: f32 = 16.0 + BUTTON + PAD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateMsg {
    Install,
    Close,
}

/// What a click on the notice or on a mark opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    /// The release that can be installed.
    #[default]
    Offer,
    /// The running version, after an update.
    Installed,
}

#[derive(Default)]
pub struct UpdateCard {
    shown: Shown,
    status: Status,
    recording: bool,
    notes: Markdown,
    scroll: ScrollModel,
    /// The line over the buttons, wrapped.
    remark: Vec<String>,
    size: (f32, f32),
    /// The notes for a screen reader.
    spoken: String,
}

impl UpdateCard {
    pub fn open(&mut self, shown: Shown) {
        *self = Self { shown, ..Self::default() };
    }

    /// Takes the state over and measures the card, so that it opens in its size.
    pub fn refresh(&mut self, gfx: &Gfx, theme: &Theme) {
        let mut widths = Widths::new();
        let mut canvas = MeasureCanvas { record: RecordingCanvas::new(), dwrite: gfx.dwrite(), widths: &mut widths };
        self.set(updater::status(), updater::recording(), theme, &mut canvas);
    }

    pub fn set(&mut self, status: Status, recording: bool, theme: &Theme, canvas: &mut dyn Canvas) {
        self.set_in(status, recording, language(), theme, canvas);
    }

    pub(crate) fn set_in(
        &mut self,
        status: Status,
        recording: bool,
        iface: Language,
        theme: &Theme,
        canvas: &mut dyn Canvas,
    ) {
        (self.status, self.recording) = (status, recording);
        let lang = if iface == Language::Uk { "uk" } else { "en" };
        let notes = match self.shown {
            Shown::Offer => self.status.offer.as_ref().map_or("", |m| m.notes_for_lang(lang).trim()),
            Shown::Installed => echo_core::update::notes::installed_notes(&self.status, VERSION, iface).unwrap_or(""),
        }
        .to_string();
        if self.notes.source() != notes {
            self.notes = Markdown::parse(&notes);
            self.scroll = ScrollModel::default();
        }
        let width = WIDTH - 2.0 * PAD;
        let text = if notes.is_empty() { 0.0 } else { self.notes.layout(width - 10.0, theme, canvas) };
        self.spoken = self.notes.plain_text();
        let view = text.min(NOTES_MAX);
        self.scroll.set_extent(text, view);
        let style = TextStyle::new(12.0, 400);
        self.remark = match self.remark_text() {
            Some(t) => wrap_plain(&t, width, |s| canvas.measure_text(s, &style).x),
            None => Vec::new(),
        };
        let notes_h = if view > 0.0 { view + 2.0 * NOTES_PAD } else { 0.0 };
        let remark_h = if self.remark.is_empty() { 0.0 } else { 12.0 + self.remark.len() as f32 * LINE };
        // Nothing between the title and the button: they move together.
        let spare = if notes_h + remark_h > 0.0 { 0.0 } else { 14.0 };
        self.size = (WIDTH, HEAD + notes_h + remark_h + FOOT - spare);
    }

    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    pub fn is_scrolling(&self) -> bool {
        self.scroll.is_moving()
    }

    pub fn is_offer(&self) -> bool {
        self.shown == Shown::Offer
    }

    /// The release on offer, unless this is "what's new" of the running one.
    fn offer(&self) -> Option<&UpdateManifest> {
        self.status.offer.as_ref().filter(|_| self.is_offer())
    }

    fn remark_text(&self) -> Option<String> {
        let offer = self.offer()?;
        match &self.status.work {
            Work::InstallFailed(why) => Some(format!("{}: {why}", tr("Update failed"))),
            Work::Waiting => Some(tr("Everything is ready. Echo restarts when the recording ends").into()),
            work if work.is_installing() => None,
            _ if self.recording => Some(tr("A recording is under way. Echo restarts only when it ends").into()),
            _ if self.status.failed.as_ref() == Some(&offer.version) => {
                Some(tr("This version did not start on this PC last time").into())
            }
            _ => None,
        }
    }

    /// What the wide bar in place of the button says, and how full it is.
    fn progress(&self) -> Option<(String, f32)> {
        Some(match self.status.work {
            Work::Downloading(p) => {
                (tr_args("Downloading {percent}%", &[("percent", &p.to_string())]), f32::from(p) / 100.0)
            }
            Work::Verifying => (tr("Checking the file…").into(), 1.0),
            Work::Waiting => (tr("Waiting for the recording to end…").into(), 1.0),
            Work::Restarting => (tr("Restarting Echo…").into(), 1.0),
            _ => return None,
        })
    }

    /// Arrows and paging scroll the notes, wherever the focus is.
    pub(super) fn key(&mut self, key: echo_ui::Key) -> KeyOutcome {
        use echo_ui::Key;
        match key {
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End => {
                self.scroll.key(key, self.scroll_height());
                KeyOutcome::Handled
            }
            Key::Tab | Key::Enter | Key::Space => KeyOutcome::Panel,
            _ => KeyOutcome::Handled,
        }
    }

    fn scroll_height(&self) -> f32 {
        self.notes.height().min(NOTES_MAX)
    }
}

fn line<A: Clone>(ui: &mut Ui<'_, A>, s: &str, r: Rect, size: f32, weight: u16, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &TextStyle::new(size, weight), color, TextOpts { align, ellipsis: true });
}

fn said<A: Clone>(ui: &mut Ui<'_, A>, key: &str, role: Role, s: &str, r: Rect) {
    let id = ui.make_id(key);
    ui.a11y_text(id, role, s, r);
}

/// Draws the card into `r`. `send` makes the action of a button; a window without actions looks at
/// what was clicked.
pub fn card<A: Clone>(
    ui: &mut Ui<'_, A>,
    card: &mut UpdateCard,
    r: Rect,
    send: impl Fn(UpdateMsg) -> A,
) -> Option<UpdateMsg> {
    let t = ui.theme().clone();
    let logo = Rect::new(r.x + PAD, r.y + PAD, LOGO, LOGO);
    ui.fill(logo, 12.0, Color::hex(0x6366f1, 1.0));
    line(ui, tr("Ec"), logo, 17.0, 700, Color::hex(0xffffff, 1.0), TextAlign::Center);

    let offer = card.offer().map(|m| (m.version.clone(), m.size_bytes));
    let title = format!("Echo {}", offer.as_ref().map_or(VERSION, |(v, _)| v));
    let below = match &offer {
        Some((_, size)) => {
            let have = tr_args("You have {version}", &[("version", VERSION)]);
            if *size > 0 {
                format!("{have}  ·  {}: {}", tr("Download size"), format_bytes_auto(*size))
            } else {
                have
            }
        }
        None if card.is_offer() => tr("You have the newest version").into(),
        None => tr("What's new in this version").into(),
    };
    let x = logo.right() + 14.0;
    let at = Rect::new(x, logo.y + 1.0, r.right() - PAD - x, 27.0);
    line(ui, &title, at, 20.0, 600, t.text_strong, TextAlign::Start);
    said(ui, "title", Role::Text, &title, at);
    let at = Rect::new(x, logo.y + 29.0, at.w, 18.0);
    line(ui, &below, at, 12.0, 400, t.text_dim, TextAlign::Start);
    said(ui, "below", Role::Text, &below, at);

    let mut y = r.y + HEAD;
    let view_h = card.scroll_height();
    if view_h > 0.0 {
        ui.fill(Rect::new(r.x + 1.0, y, r.w - 2.0, 1.0), 0.0, t.divider);
        // A short screen leaves the notes less room; the buttons keep theirs.
        let remark_h = if card.remark.is_empty() { 0.0 } else { 12.0 + card.remark.len() as f32 * LINE };
        let room = (r.bottom() - FOOT - remark_h - y - 2.0 * NOTES_PAD).max(40.0);
        let view = Rect::new(r.x + PAD, y + NOTES_PAD, r.w - 2.0 * PAD, view_h.min(room));
        let id = ui.make_id("notes");
        card.scroll.set_extent(card.notes.height(), view.h);
        ui.scroll_events(id, view, &mut card.scroll, true);
        let mut spec: Spec<A> = Spec::new(Role::Pane, tr("What's new"));
        spec.scroll = true;
        spec.draggable = card.scroll.thumb(view).is_some();
        ui.widget(id, view, spec);
        let origin = Point::new(view.x, view.y - card.scroll.offset());
        ui.clip(view, 0.0, |ui| card.notes.paint_in_ui(ui, origin, |_| None));
        ui.scroll_thumb(id, view, &card.scroll);
        said(ui, "notes-text", Role::Text, &card.spoken, view);
        y = view.bottom() + NOTES_PAD;
        ui.fill(Rect::new(r.x + 1.0, y - 1.0, r.w - 2.0, 1.0), 0.0, t.divider);
    }
    if !card.remark.is_empty() {
        let bad = matches!(card.status.work, Work::InstallFailed(_));
        let area = Rect::new(r.x + PAD, y + 12.0, r.w - 2.0 * PAD, card.remark.len() as f32 * LINE);
        for (i, s) in card.remark.iter().enumerate() {
            let at = Rect::new(area.x, area.y + i as f32 * LINE, area.w, LINE);
            line(ui, s, at, 12.0, 400, if bad { t.danger } else { t.text }, TextAlign::Start);
        }
        said(ui, "remark", Role::Text, &card.remark.join(" "), area);
    }

    let row = Rect::new(r.x + PAD, r.bottom() - PAD - BUTTON, r.w - 2.0 * PAD, BUTTON);
    let wide = |ui: &mut Ui<'_, A>, s: &str| (ui.measure(s, &t.font_label).x + 36.0).ceil().max(104.0);
    let mut clicked = None;
    let mut button = |ui: &mut Ui<'_, A>, at: Rect, s: &str, kind: ButtonKind, msg: UpdateMsg| {
        if ui.button_kind_at(at, s, kind, send(msg)).clicked {
            clicked = Some(msg);
        }
    };
    if let (Some(_), Some((text, part))) = (&offer, card.progress()) {
        let close = tr("Close");
        let w = wide(ui, close);
        button(ui, Rect::new(row.x, row.y, w, row.h), close, ButtonKind::Secondary, UpdateMsg::Close);
        progress(ui, Rect::new(row.x + w + 10.0, row.y, row.w - w - 10.0, row.h), &text, part);
    } else if offer.is_some() {
        let main = match card.status.work {
            Work::InstallFailed(_) => tr("Try again"),
            _ if card.recording => tr("Update after the recording"),
            _ => tr("Update now"),
        };
        let (w, later) = (wide(ui, main), tr("Later"));
        let at = Rect::new(row.right() - w, row.y, w, row.h);
        let lw = wide(ui, later);
        button(ui, Rect::new(at.x - 10.0 - lw, row.y, lw, row.h), later, ButtonKind::Secondary, UpdateMsg::Close);
        button(ui, at, main, ButtonKind::Primary, UpdateMsg::Install);
    } else {
        let close = tr("Close");
        let w = wide(ui, close);
        button(ui, Rect::new(row.right() - w, row.y, w, row.h), close, ButtonKind::Secondary, UpdateMsg::Close);
    }
    clicked
}

/// The button that became a bar: its words stay readable on both parts.
fn progress<A: Clone>(ui: &mut Ui<'_, A>, r: Rect, text: &str, part: f32) {
    let t = ui.theme().clone();
    let id = ui.make_id("progress");
    let percent = (part * 100.0).round();
    ui.a11y_value(id, Role::ProgressBar, text, Some(format!("{percent:.0}%")), Some((0.0, 100.0, percent)), r);
    ui.fill(r, t.radius_md, t.track);
    let full = Rect::new(r.x, r.y, (r.w * part).round(), r.h);
    let rest = Rect::new(full.right(), r.y, r.w - full.w, r.h);
    ui.clip(full, 0.0, |ui| {
        ui.fill(r, t.radius_md, t.accent);
        line(ui, text, r, 13.0, 600, t.on_accent, TextAlign::Center);
    });
    ui.clip(rest, 0.0, |ui| line(ui, text, r, 13.0, 600, t.text, TextAlign::Center));
}
