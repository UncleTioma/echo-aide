//! The update card as a small window of its own, for an Echo that shows no bar.

use echo_core::{i18n::tr, settings::Settings};
use echo_gfx::Gfx;
use echo_ui::{Event, Rect, Theme, Ui};

use super::popups::update::{card, Shown, UpdateCard, UpdateMsg};
use super::{host::Page, services, updater};

pub struct UpdatePage {
    settings: Settings,
    card: UpdateCard,
    status: echo_core::update::desk::Status,
    recording: bool,
    language: echo_core::i18n::Language,
    max_height: f32,
    done: bool,
}

impl UpdatePage {
    pub fn new(shown: Shown, settings: Settings) -> Self {
        let mut card = UpdateCard::default();
        card.open(shown);
        let (status, recording) = (updater::status(), updater::recording());
        let language = echo_core::i18n::language();
        Self { settings, card, status, recording, language, max_height: f32::MAX, done: false }
    }

    /// The window opens in the size of the card.
    pub fn measured(mut self, gfx: &Gfx) -> Self {
        self.card.refresh(gfx, &self.theme());
        self
    }
}

impl Page for UpdatePage {
    fn title(&self) -> String {
        tr("Echo update").into()
    }

    fn size(&self) -> (f32, f32) {
        let (w, h) = self.card.size();
        (w, h.min(self.max_height))
    }

    fn set_max_height(&mut self, height: f32) {
        self.max_height = height;
    }

    fn theme(&self) -> Theme {
        services::theme_of(&self.settings)
    }

    fn view(&mut self, ui: &mut Ui<'_, ()>) {
        let theme = ui.theme();
        self.card.set(self.status.clone(), self.recording, theme, ui.canvas());
        let (w, h) = self.size();
        let clicked = card(ui, &mut self.card, Rect::new(0.0, 0.0, w, h), |_| ());
        match clicked {
            Some(UpdateMsg::Install) => updater::install(),
            Some(UpdateMsg::Close) => self.done = true,
            None => self.done |= ui.events().iter().any(|e| matches!(e, Event::Escape)),
        }
    }

    fn poll(&mut self) -> bool {
        let (status, recording, language) = (updater::status(), updater::recording(), echo_core::i18n::language());
        let changed = status != self.status || recording != self.recording || language != self.language;
        (self.status, self.recording, self.language) = (status, recording, language);
        changed
    }

    fn wants_close(&self) -> bool {
        self.done
    }

    fn frameless(&self) -> bool {
        true
    }

    fn drag_zone(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size().0, 84.0)
    }
}
