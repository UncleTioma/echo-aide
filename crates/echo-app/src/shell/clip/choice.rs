//! What a click on the pill's one notice about the clipboard history opens: what is kept, and the switch.

use echo_core::{
    clip::intro::Notice,
    i18n::{tr, tr_args},
    keys::Trigger,
    settings::Settings,
    settings_form::{self as form, Context, Id},
};
use echo_ui::{ButtonKind, Event, Rect, Role, TextAlign, TextOpts, Theme, Ui};

use crate::shell::{host::Page, services, settings_look::wrap_lines};

const WIDTH: f32 = 440.0;
const PAD: f32 = 20.0;
const LINE: f32 = 20.0;
const BUTTON_H: f32 = 34.0;

/// The same words wherever the history is explained: the setup, this window, the hint.
pub fn about(s: &Settings) -> String {
    let choices = form::choices(Id::ClipboardKeep, s, &Context::default());
    let time = choices.into_iter().find(|(id, _)| *id == s.clipboard_history_keep).map(|(_, name)| name);
    let mut text = tr_args(
        "What you copy is kept on this PC only, encrypted, and deleted after {time} unless you pin it. What password managers mark as private is not kept.",
        &[("time", &time.unwrap_or_default())],
    );
    if matches!(Trigger::parse(&s.clipboard_hotkey), Ok(Trigger::Chord(_))) {
        text += " ";
        text +=
            &tr_args("{key} opens it instead of the clipboard history of Windows.", &[("key", &s.clipboard_hotkey)]);
    }
    text
}

/// The two lines on the pill, as long as it has room for.
pub fn notice_text(notice: Notice) -> (&'static str, &'static str) {
    match notice {
        Notice::Offer => (tr("Win+V can keep copies"), tr("Click to turn it on")),
        Notice::Kept => (tr("Echo keeps what you copy"), tr("Click for details")),
    }
}

pub struct ChoicePage {
    settings: Settings,
    notice: Notice,
    height: f32,
    /// The switch as the user wants it; closing the window is no answer.
    pub answer: Option<bool>,
    done: bool,
}

impl ChoicePage {
    /// About the switch as it is now, however old the notice.
    pub fn new(settings: Settings) -> Self {
        let notice = if settings.clipboard_history_enabled { Notice::Kept } else { Notice::Offer };
        Self { settings, notice, height: 200.0, answer: None, done: false }
    }
}

impl Page for ChoicePage {
    fn title(&self) -> String {
        tr("Clipboard history").into()
    }

    fn size(&self) -> (f32, f32) {
        (WIDTH, self.height)
    }

    fn theme(&self) -> Theme {
        services::theme_of(&self.settings)
    }

    fn view(&mut self, ui: &mut Ui<'_, ()>) {
        let t = ui.theme().clone();
        ui.fill(Rect::new(0.0, 0.0, WIDTH, self.height), 0.0, t.popup_solid);
        let w = WIDTH - 2.0 * PAD;
        let title = match self.notice {
            Notice::Offer => tr("Win+V can keep what you copied"),
            Notice::Kept => tr("Echo keeps what you copy"),
        };
        let r = Rect::new(PAD, 18.0, w, 26.0);
        ui.draw_text(title, r, &t.font_title, t.text_strong, TextOpts { align: TextAlign::Start, ellipsis: true });
        let id = ui.make_id("title");
        ui.a11y_text(id, Role::Text, title, r);
        let text = about(&self.settings);
        let lines = wrap_lines(ui, &text, w, &t.font_body);
        let mut y = r.bottom() + 8.0;
        let body = Rect::new(PAD, y, w, lines.len() as f32 * LINE);
        for line in &lines {
            let at = Rect::new(PAD, y, w + 2.0, LINE);
            ui.draw_text(line, at, &t.font_body, t.text_dim, TextOpts::default());
            y += LINE;
        }
        let id = ui.make_id("about");
        ui.a11y_text(id, Role::Text, &text, body);
        y += 18.0;
        let (yes, no, no_means) = match self.notice {
            Notice::Offer => (tr("Turn on"), tr("No, thanks"), None),
            Notice::Kept => (tr("Keep it on"), tr("Turn off and delete"), Some(false)),
        };
        let half = (w - 8.0) / 2.0;
        if ui.button_kind_at(Rect::new(PAD, y, half, BUTTON_H), yes, ButtonKind::Primary, ()).clicked {
            self.answer = (self.notice == Notice::Offer).then_some(true);
            self.done = true;
        }
        if ui.button_at(Rect::new(PAD + half + 8.0, y, half, BUTTON_H), no, ()).clicked {
            self.answer = no_means;
            self.done = true;
        }
        self.done |= ui.events().iter().any(|e| matches!(e, Event::Escape));
        self.height = y + BUTTON_H + PAD;
    }

    fn wants_close(&self) -> bool {
        self.done
    }

    fn frameless(&self) -> bool {
        true
    }

    fn drag_zone(&self) -> Rect {
        Rect::new(0.0, 0.0, WIDTH, 48.0)
    }
}
