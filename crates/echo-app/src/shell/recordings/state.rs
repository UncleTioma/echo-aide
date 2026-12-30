//! What the panel holds and what its presses do.

use std::{io, path::Path, path::PathBuf, time::Duration};

use echo_core::{
    i18n::tr,
    recordings::{self as core, ListModel, Made, Rec, SummaryKind},
    settings::Settings,
    settings_store,
    textbox::TextBox,
};
use echo_ui::{markdown::Markdown, Rect, ScrollModel};
use echo_voice::dictaphone::{ChannelMute, PlayerStatus};

use super::backend::Backend;
use super::edit::{EditOutcome, EditTarget, InlineEdit};
use super::transcript::Transcript;
use crate::shell::settings_ui::Effect;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tab {
    Transcript,
    Answer(SummaryKind),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Confirm {
    DeleteAudio,
    Delete,
    Send(SummaryKind),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Menu {
    More,
    KeepDays,
}

#[derive(Clone)]
pub(super) enum Do {
    Select(usize),
    EditTitle,
    /// Track id and the turn that was clicked.
    EditSpeaker(String, usize),
    Play,
    Seek(u64),
    Mute(ChannelMute),
    Retranscribe,
    Ask(SummaryKind),
    Show(Tab),
    Copy,
    Export,
    OpenFolder,
    DeleteAudio,
    Delete,
    Menu(Option<Menu>),
    Options,
    KeepDays(i32),
    CallPrompt,
    Browsers,
    AutoStop,
    ImportOld,
    Anonymize,
}

/// What one paint of the panel asks of its host.
#[derive(Default)]
pub struct Painted {
    pub close: bool,
    /// Something changed after it was drawn: paint once more.
    pub again: bool,
}

pub struct RecordingsPage {
    pub(super) backend: Box<dyn Backend>,
    pub settings: Settings,
    pub(super) dir: Option<PathBuf>,
    pub(super) list: ListModel,
    pub(super) list_scroll: ScrollModel,
    /// The selected tile is scrolled into view on the next paint.
    pub(super) reveal: bool,
    pub(super) tab: Tab,
    pub(super) transcript: String,
    pub(super) turns: Transcript,
    pub(super) summary: Option<Made>,
    pub(super) spec: Option<Made>,
    pub(super) body: Markdown,
    pub(super) scroll: ScrollModel,
    pub(super) confirm: Option<Confirm>,
    pub(super) menu: Option<Menu>,
    /// The row the arrows are on.
    pub(super) menu_row: Option<usize>,
    /// Where the open menu hangs from.
    pub(super) anchor: Rect,
    pub(super) options_open: bool,
    pub(super) options_scroll: ScrollModel,
    pub(super) options_view: Rect,
    /// The recording and kind being asked about.
    pub(super) pending: Option<(String, SummaryKind)>,
    pub(super) editing: Option<InlineEdit>,
    pub(super) importing: bool,
    pub(super) import_status: String,
    pub(super) message: String,
    /// The message reports a failure.
    pub(super) bad: bool,
    /// The player position as last drawn, in quarter seconds.
    pub(super) drawn: (u64, PlayerStatus),
    /// Settings were saved; the app takes them over.
    pub changed: bool,
    /// Folders to open, for the app.
    pub effects: Vec<Effect>,
}

impl RecordingsPage {
    pub fn new(backend: Box<dyn Backend>, settings: Settings, dir: Option<PathBuf>) -> Self {
        let mut page = Self {
            backend,
            settings,
            dir,
            list: ListModel::default(),
            list_scroll: ScrollModel::default(),
            reveal: true,
            tab: Tab::Transcript,
            transcript: String::new(),
            turns: Transcript::default(),
            summary: None,
            spec: None,
            body: Markdown::parse(""),
            scroll: ScrollModel::default(),
            confirm: None,
            menu: None,
            menu_row: None,
            anchor: Rect::default(),
            options_open: false,
            options_scroll: ScrollModel::default(),
            options_view: Rect::default(),
            pending: None,
            editing: None,
            importing: false,
            import_status: String::new(),
            message: String::new(),
            bad: false,
            drawn: (0, PlayerStatus::Stopped),
            changed: false,
            effects: Vec::new(),
        };
        page.backend.cleanup(page.settings.recorder_keep_audio_days);
        page.reload();
        page.open();
        page
    }

    pub(super) fn selected(&self) -> Option<Rec> {
        self.list.selected().cloned()
    }

    /// Shows the recording with `id`, if there is one.
    pub fn select_id(&mut self, id: &str) {
        self.reload();
        if let Some(i) = self.list.items().iter().position(|r| r.id == id) {
            self.apply(Do::Select(i));
        }
    }

    /// The recording a question typed now is about: one on screen with a transcript.
    pub fn ask_target(&self) -> Option<&str> {
        let shown = !self.options_open && !self.transcript.is_empty();
        self.list.selected().filter(|_| shown).map(|r| r.id.as_str())
    }

    /// The chat linked to the shown recording, created on first use.
    pub fn link_chat(&mut self, data_dir: &Path) -> Option<io::Result<String>> {
        let id = self.ask_target()?.to_string();
        Some(self.backend.link_chat(data_dir, &id))
    }

    /// Typing belongs to the panel, not to the composer.
    pub fn owns_keys(&self) -> bool {
        self.editing.is_some() || self.menu.is_some()
    }

    /// A question waits for its answer.
    pub fn is_asking(&self) -> bool {
        self.confirm.is_some()
    }

    /// Esc: the innermost thing that is open goes first. False leaves it to the host.
    pub fn escape(&mut self) -> bool {
        if self.editing.take().is_some() || self.menu.take().is_some() {
            self.confirm = None;
            return true;
        }
        if self.confirm.take().is_some() {
            self.note("");
            return true;
        }
        std::mem::take(&mut self.options_open)
    }

    /// Wraps the text again: an offline picture measured it first without real fonts.
    pub fn relayout(&mut self) {
        self.turns.forget_layout();
        self.body = Markdown::parse(self.body.source());
    }

    pub fn set_settings(&mut self, settings: &Settings) {
        self.settings = settings.clone();
    }

    pub fn is_scrolling(&self) -> bool {
        self.scroll.is_moving() || self.list_scroll.is_moving() || self.options_scroll.is_moving()
    }

    /// Keeps a control reached with Tab inside the options view.
    pub fn scroll_into_view(&mut self, rect: Rect) -> bool {
        let view = self.options_view;
        if !self.options_open || view.is_empty() || rect.x < view.x || rect.y < view.y - self.options_scroll.max() {
            return false;
        }
        let before = self.options_scroll.offset();
        if rect.y < view.y {
            self.options_scroll.scroll_to(before - (view.y - rect.y) - 12.0);
        } else if rect.bottom() > view.bottom() {
            self.options_scroll.scroll_to(before + rect.bottom() - view.bottom() + 12.0);
        }
        self.options_scroll.offset() != before
    }

    pub(super) fn note(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.bad = false;
    }

    pub(super) fn fail(&mut self, error: impl Into<String>) {
        self.message = error.into();
        self.bad = true;
    }

    pub(super) fn reload(&mut self) {
        let before = self.selected();
        let rows = self.backend.list();
        self.list.set(rows);
        let after = self.selected();
        if before.as_ref().map(|r| &r.id) != after.as_ref().map(|r| &r.id) {
            self.open();
        } else if let Some(rec) = after {
            // A new transcript replaces the old one and makes the cached answers stale.
            let transcript = self.backend.transcript(&rec.id);
            if transcript != self.transcript {
                self.transcript = transcript;
                self.turns.set(&self.backend.segments(&rec.id));
                self.summary = self.backend.cached(&rec.id, SummaryKind::Summary);
                self.spec = self.backend.cached(&rec.id, SummaryKind::Spec);
                self.show(self.tab);
            }
        }
    }

    /// Reads what belongs to the selected recording.
    pub(super) fn open(&mut self) {
        self.confirm = None;
        self.menu = None;
        self.editing = None;
        self.note("");
        self.backend.stop_playback();
        let rec = self.selected();
        let id = rec.as_ref().map(|r| r.id.as_str()).unwrap_or_default();
        self.transcript = if id.is_empty() { String::new() } else { self.backend.transcript(id) };
        let segments = if id.is_empty() { Vec::new() } else { self.backend.segments(id) };
        self.turns.set(&segments);
        self.scroll = ScrollModel::default();
        self.summary = self.backend.cached(id, SummaryKind::Summary);
        self.spec = self.backend.cached(id, SummaryKind::Spec);
        self.pending = (!id.is_empty()).then(|| self.backend.pending_for(id).map(|k| (id.to_string(), k))).flatten();
        if self.pending.is_some() {
            self.note(tr("Working…"));
        }
        if rec.as_ref().is_some_and(|r| r.has_audio && !r.busy) {
            if let Err(e) = self.backend.load(id) {
                self.fail(e);
            }
        }
        self.show(Tab::Transcript);
    }

    pub(super) fn answer_of(&self, kind: SummaryKind) -> Option<&Made> {
        match kind {
            SummaryKind::Summary => self.summary.as_ref(),
            SummaryKind::Spec => self.spec.as_ref(),
        }
    }

    fn show(&mut self, tab: Tab) {
        let tab = match tab {
            Tab::Answer(kind) if self.answer_of(kind).is_none() => Tab::Transcript,
            tab => tab,
        };
        let text = match tab {
            Tab::Transcript => String::new(),
            Tab::Answer(kind) => self.answer_of(kind).map(|m| m.text.clone()).unwrap_or_default(),
        };
        if tab != self.tab || text != self.body.source() {
            self.tab = tab;
            self.body = Markdown::parse(&text);
            self.scroll = ScrollModel::default();
        }
    }

    /// The cloud, a fallback there included, gets the raw transcript only after a second press.
    fn needs_consent(&self) -> bool {
        !core::anonymize(&self.settings) && core::may_reach_cloud(&self.settings)
    }

    fn save(&mut self, change: impl Fn(&mut Settings)) {
        change(&mut self.settings);
        if let Some(dir) = &self.dir {
            match settings_store::update(dir, &change) {
                Ok(s) => self.settings = s,
                Err(e) => self.fail(e.to_string()),
            }
        }
        self.changed = true;
    }

    pub(super) fn title_of(rec: &Rec) -> &str {
        if rec.title.is_empty() {
            &rec.date
        } else {
            &rec.title
        }
    }

    fn export(&mut self) {
        let Some(rec) = self.selected() else { return };
        let title = Self::title_of(&rec);
        let transcript = core::transcript_markdown(&self.transcript);
        let text = |made: &'_ Option<Made>| made.as_ref().map(|m| m.text.clone()).unwrap_or_default();
        let (summary, spec) = (text(&self.summary), text(&self.spec));
        let markdown = core::report(
            title,
            &[(tr("Summary"), &summary), (tr("Technical specification"), &spec), (tr("Transcript"), &transcript)],
        );
        self.backend.export(title, markdown);
    }

    fn shown_text(&self) -> &str {
        match self.tab {
            Tab::Transcript => &self.transcript,
            Tab::Answer(_) => self.body.source(),
        }
    }

    pub(super) fn apply(&mut self, action: Do) {
        // Any other press cancels a pending confirmation.
        let armed = self.confirm.take();
        if !matches!(action, Do::Menu(_) | Do::DeleteAudio | Do::Delete) {
            self.menu = None;
        }
        let global = matches!(
            action,
            Do::Menu(_) | Do::Options | Do::KeepDays(_) | Do::CallPrompt | Do::Browsers | Do::AutoStop | Do::ImportOld
        );
        let Some(rec) = self.selected().or_else(|| global.then(Rec::default)) else {
            return;
        };
        let id = rec.id.as_str();
        let result = match action {
            Do::Select(i) => {
                if Some(i) != self.list.selected_index() {
                    self.list.select(i);
                    self.open();
                }
                self.options_open = false;
                self.reveal = true;
                Ok(())
            }
            Do::EditTitle => {
                self.editing = Some(InlineEdit {
                    rec_id: rec.id.clone(),
                    target: EditTarget::Title,
                    original: rec.title.clone(),
                    box_: TextBox::from_text(&rec.title),
                    had_focus: false,
                    just_opened: true,
                });
                Ok(())
            }
            Do::EditSpeaker(track, turn) => {
                if let Some(sp) = rec.speakers.iter().find(|s| s.id == track) {
                    self.editing = Some(InlineEdit {
                        rec_id: rec.id.clone(),
                        target: EditTarget::Speaker(sp.id.clone(), turn),
                        original: sp.label.clone(),
                        box_: TextBox::from_text(&sp.label),
                        had_focus: false,
                        just_opened: true,
                    });
                }
                Ok(())
            }
            Do::Play => self.backend.toggle_play(),
            Do::Seek(ms) => {
                self.backend.seek_ms(ms);
                Ok(())
            }
            Do::Mute(mute) => {
                self.backend.mute(mute);
                Ok(())
            }
            Do::Retranscribe => self.backend.retranscribe(id).map(|()| self.reload()),
            Do::Show(tab) => {
                self.show(tab);
                Ok(())
            }
            Do::Ask(kind) => {
                if self.answer_of(kind).is_some_and(|m| !core::needs_remake(&self.settings, m)) {
                    self.show(Tab::Answer(kind));
                } else if self.needs_consent() && armed != Some(Confirm::Send(kind)) {
                    self.confirm = Some(Confirm::Send(kind));
                    self.note(tr(
                        "The transcript will be sent to the AI provider as it is. Press again to send, or turn on Anonymize first.",
                    ));
                } else {
                    self.note(tr("Working…"));
                    self.pending = Some((rec.id.clone(), kind));
                    self.backend.ask(id, kind, &self.settings);
                }
                Ok(())
            }
            Do::Copy => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    let _ = echo_platform::screen::set_clipboard_text(self.shown_text());
                }
                self.note(tr("Copied"));
                Ok(())
            }
            Do::Export => {
                self.export();
                Ok(())
            }
            Do::OpenFolder => {
                if let Some(dir) = &self.dir {
                    self.effects.push(Effect::OpenFolder(dir.join("recordings")));
                }
                Ok(())
            }
            Do::DeleteAudio if armed == Some(Confirm::DeleteAudio) => {
                self.menu = None;
                self.backend.delete_audio(id).map(|()| {
                    self.reload();
                    self.open();
                })
            }
            Do::DeleteAudio => {
                self.confirm = Some(Confirm::DeleteAudio);
                Ok(())
            }
            Do::Delete if armed == Some(Confirm::Delete) => {
                self.menu = None;
                self.backend.delete(id).map(|()| self.reload())
            }
            Do::Delete => {
                self.confirm = Some(Confirm::Delete);
                Ok(())
            }
            Do::Menu(menu) => {
                self.menu = menu;
                self.menu_row = None;
                Ok(())
            }
            Do::Options => {
                self.options_open = !self.options_open;
                self.options_scroll = ScrollModel::default();
                self.editing = None;
                Ok(())
            }
            // Cleanup waits for the panel to be opened again, so trying the choices cannot
            // delete anything by accident.
            Do::KeepDays(days) => {
                self.save(|s| s.recorder_keep_audio_days = days);
                Ok(())
            }
            Do::CallPrompt => {
                let on = !self.settings.recorder_call_prompt;
                self.save(|s| s.recorder_call_prompt = on);
                Ok(())
            }
            Do::Browsers => {
                let on = !self.settings.recorder_call_prompt_browsers;
                self.save(|s| s.recorder_call_prompt_browsers = on);
                Ok(())
            }
            Do::AutoStop => {
                let on = !self.settings.recorder_call_auto_stop;
                self.save(|s| s.recorder_call_auto_stop = on);
                Ok(())
            }
            // The general setting stays: it also decides for the chat and its pictures.
            Do::Anonymize => {
                self.note("");
                if core::may_reach_cloud(&self.settings) {
                    let on = !core::anonymize(&self.settings);
                    self.save(|s| s.recorder_anonymize = Some(on));
                }
                Ok(())
            }
            Do::ImportOld => {
                if !self.importing {
                    self.importing = true;
                    self.import_status = tr("Working…").into();
                    self.backend.import_old();
                }
                Ok(())
            }
        };
        if let Err(e) = result {
            self.fail(e);
        }
    }

    /// Takes what the engine reports; true when the picture may differ.
    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        if self.backend.changed() {
            self.reload();
            dirty = true;
        }
        while let Some(res) = self.backend.import_result() {
            dirty = true;
            self.importing = false;
            match res {
                Ok(counts) => {
                    self.import_status = counts.summary_line();
                    self.reload();
                }
                Err(e) => self.import_status = e,
            }
        }
        while let Some(answer) = self.backend.answer() {
            dirty = true;
            if self.pending.as_ref().is_some_and(|(id, kind)| *id == answer.id && *kind == answer.kind) {
                self.pending = None;
            }
            if self.selected().is_none_or(|r| r.id != answer.id) {
                continue;
            }
            match answer.result {
                Ok(made) => {
                    match answer.kind {
                        SummaryKind::Summary => self.summary = Some(made),
                        SummaryKind::Spec => self.spec = Some(made),
                    }
                    self.note("");
                    self.show(Tab::Answer(answer.kind));
                }
                Err(e) => self.fail(e),
            }
        }
        if let Some(message) = self.backend.notice() {
            self.note(message);
            dirty = true;
        }
        let player = self.backend.player();
        if let Some(error) = player.error.filter(|e| *e != self.message) {
            self.fail(error);
            dirty = true;
        }
        dirty || (player.position_ms / 250, player.status) != self.drawn
    }

    /// The position moves only while playing.
    pub fn wake(&self) -> Option<Duration> {
        (self.drawn.1 == PlayerStatus::Playing).then(|| Duration::from_millis(250))
    }

    /// The panel goes away: an open edit is kept, playback stops.
    pub fn close(&mut self) {
        self.finish_edit(EditOutcome { explicit: false });
        self.backend.stop_playback();
    }
}
