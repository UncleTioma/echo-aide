//! A backend with made-up recordings, for the offline render and the tests.

use std::{cell::Cell, cell::RefCell, io, path::Path, rc::Rc};

use echo_core::{
    i18n::{set_language, tr, Language},
    recordings::{DraftSegment, ImportCounts, Made, Rec, RecStatus, Source, Speaker, SummaryKind},
    settings::Settings,
};
use echo_voice::dictaphone::{ChannelMute, PlayerState, PlayerStatus};

use super::{
    backend::{Answer, Backend},
    state::Tab,
    Do, Menu, RecordingsPage,
};

#[derive(Default)]
pub struct Sample {
    pub rows: Vec<Rec>,
    pub uk: bool,
    pub calls: Rc<RefCell<Vec<String>>>,
    pub answers: Vec<Answer>,
    pub pending: Option<(String, SummaryKind)>,
    pub import_results: Vec<Result<ImportCounts, String>>,
    /// Recordings without a transcript.
    pub silent: bool,
    pub summary: Option<Made>,
    /// What `link_chat` answers.
    pub linked: String,
    /// How often playback was told to stop.
    pub stops: Rc<Cell<u32>>,
}

pub fn rows(uk: bool) -> Vec<Rec> {
    let t = |en: &'static str, ua: &'static str| if uk { ua } else { en };
    let row = |id: &str, title: &str, started_ms, date: &str, duration_ms, has_audio| Rec {
        id: id.into(),
        title: title.into(),
        started_ms,
        date: date.into(),
        duration_ms,
        has_audio,
        speakers: vec![
            Speaker { id: "mic".into(), label: t("Me", "Я").into() },
            Speaker { id: "system".into(), label: t("Speaker", "Співрозмовник").into() },
        ],
        ..Rec::default()
    };
    vec![
        row("a", t("Planning call", "Дзвінок про план"), 3, "26.12 14:05", 1_934_000, true),
        row("b", t("Client demo", "Демо для клієнта"), 2, "24.12 10:30", 3_725_000, true),
        row("c", t("Voice note", "Голосова нотатка"), 1, "19.12 18:12", 95_000, false),
    ]
}

const LINES: [(&str, i64, &str, &str); 6] = [
    ("mic", 4_000, "Hi! Let's start with the plan for the week.", "Привіт! Почнімо з плану на тиждень."),
    (
        "system",
        9_000,
        "The release first, then the docs. The installer still needs a signature, so leave a day for that.",
        "Спочатку реліз, потім документація. Інсталятор ще треба підписати, тож залиш на це окремий день.",
    ),
    ("mic", 21_000, "Then I take the recordings window.", "Тоді я беру вікно записів."),
    (
        "system",
        34_000,
        "Good. Show me the panel inside the chat on Wednesday.",
        "Добре. Покажи мені панель усередині чату в середу.",
    ),
    (
        "mic",
        52_000,
        "Wednesday works. I will send the pictures before that.",
        "Середа підходить. Картинки надішлю раніше.",
    ),
    ("system", 63_000, "Then we are done.", "Тоді на цьому все."),
];

impl Backend for Sample {
    fn changed(&mut self) -> bool {
        false
    }
    fn list(&mut self) -> Vec<Rec> {
        self.rows.clone()
    }
    fn transcript(&mut self, id: &str) -> String {
        let speakers = self.rows.iter().find(|r| r.id == id).map(|r| r.speakers.clone()).unwrap_or_default();
        self.segments(id)
            .iter()
            .map(|s| {
                let fallback = match (s.track.as_str(), self.uk) {
                    ("mic", false) => "Me",
                    ("mic", true) => "Я",
                    (_, false) => "Speaker",
                    (_, true) => "Співрозмовник",
                };
                let name = speakers.iter().find(|sp| sp.id == s.track).map_or(fallback, |sp| sp.label.as_str());
                format!("[{}] {name}: {}", echo_core::recordings::clock_text(s.start_ms), s.text)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn segments(&mut self, _: &str) -> Vec<DraftSegment> {
        if self.silent {
            return Vec::new();
        }
        LINES
            .iter()
            .map(|&(track, start_ms, en, uk)| DraftSegment {
                track: track.into(),
                start_ms,
                end_ms: start_ms + 3_000,
                text: if self.uk { uk } else { en }.into(),
            })
            .collect()
    }
    fn link_chat(&mut self, _: &Path, id: &str) -> io::Result<String> {
        self.calls.borrow_mut().push(format!("link_chat {id}"));
        Ok(self.linked.clone())
    }
    fn rename(&mut self, id: &str, title: &str) -> Result<(), String> {
        self.calls.borrow_mut().push(format!("rename {id} {title}"));
        if title.is_empty() {
            return Err(tr("Please specify a title").into());
        }
        if let Some(row) = self.rows.iter_mut().find(|r| r.id == id) {
            row.title = title.to_string();
        }
        Ok(())
    }
    fn rename_speaker(&mut self, id: &str, track_id: &str, label: &str) -> Result<(), String> {
        self.calls.borrow_mut().push(format!("rename_speaker {id} {track_id} {label}"));
        if label.is_empty() {
            return Err(tr("Please specify a speaker name").into());
        }
        if let Some(row) = self.rows.iter_mut().find(|r| r.id == id) {
            if let Some(sp) = row.speakers.iter_mut().find(|s| s.id == track_id) {
                sp.label = label.to_string();
            }
        }
        Ok(())
    }
    fn retranscribe(&mut self, id: &str) -> Result<(), String> {
        self.calls.borrow_mut().push(format!("retranscribe {id}"));
        Ok(())
    }
    fn delete_audio(&mut self, id: &str) -> Result<(), String> {
        self.calls.borrow_mut().push(format!("delete_audio {id}"));
        Ok(())
    }
    fn delete(&mut self, id: &str) -> Result<(), String> {
        self.calls.borrow_mut().push(format!("delete {id}"));
        self.rows.retain(|r| r.id != id);
        Ok(())
    }
    fn load(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn toggle_play(&mut self) -> Result<(), String> {
        self.calls.borrow_mut().push("toggle_play".into());
        Ok(())
    }
    fn seek_ms(&mut self, ms: u64) {
        self.calls.borrow_mut().push(format!("seek {ms}"));
    }
    fn mute(&mut self, mute: ChannelMute) {
        self.calls.borrow_mut().push(format!("mute {} {}", mute.left_mic, mute.right_other));
    }
    fn player(&mut self) -> PlayerState {
        PlayerState {
            status: PlayerStatus::Paused,
            position_ms: 642_000,
            duration_ms: 1_934_000,
            ..PlayerState::default()
        }
    }
    fn stop_playback(&mut self) {
        self.stops.set(self.stops.get() + 1);
    }
    fn cached(&mut self, _: &str, kind: SummaryKind) -> Option<Made> {
        self.summary.clone().filter(|_| kind == SummaryKind::Summary)
    }
    fn pending_for(&self, id: &str) -> Option<SummaryKind> {
        self.pending.as_ref().filter(|(pid, _)| pid == id).map(|(_, k)| *k)
    }
    fn ask(&mut self, id: &str, kind: SummaryKind, _: &Settings) {
        self.calls.borrow_mut().push(format!("ask {id} {}", kind.id()));
    }
    fn answer(&mut self) -> Option<Answer> {
        self.answers.pop()
    }
    fn export(&mut self, title: &str, _: String) {
        self.calls.borrow_mut().push(format!("export {title}"));
    }
    fn notice(&mut self) -> Option<String> {
        None
    }
    fn import_old(&mut self) {
        self.calls.borrow_mut().push("import_old".into());
    }
    fn import_result(&mut self) -> Option<Result<ImportCounts, String>> {
        self.import_results.pop()
    }
    fn cleanup(&mut self, days: i32) {
        self.calls.borrow_mut().push(format!("cleanup {days}"));
    }
}

/// The panel in one of the states `--render recordings state=` knows.
fn page(state: &str, mut settings: Settings, uk: bool) -> Result<RecordingsPage, String> {
    let mut sample = Sample { rows: rows(uk), uk, ..Sample::default() };
    let first = &mut sample.rows[0];
    match state {
        "" | "menu" | "options" | "consent" => {}
        "local" => settings.ai_provider = "ollama".into(),
        "empty" => sample.rows.clear(),
        "live" => {
            first.status = RecStatus::Recording;
            first.busy = true;
            let note = if uk {
                "Збережений мікрофон не підключений — використано типовий мікрофон Windows"
            } else {
                "Saved microphone is not connected — using Windows default"
            };
            first.notes = vec![note.into()];
        }
        "transcribing" => {
            first.status = RecStatus::Transcribing;
            first.busy = true;
            first.percent = 40;
        }
        "failed" => {
            first.status = RecStatus::Failed;
            first.error = if uk {
                "Модель розпізнавання не запустилася"
            } else {
                "The speech model did not start"
            }
            .into();
            sample.silent = true;
        }
        "nospeech" => {
            first.mic_quiet = true;
            sample.silent = true;
        }
        "summary" | "anonymized" => {
            let anonymized = state == "anonymized";
            settings.recorder_anonymize = Some(anonymized);
            let source = if anonymized { Source::Anonymized } else { Source::Plain };
            let text = if uk {
                "## Підсумок\n\nДомовилися про **порядок тижня**: спочатку реліз, потім документація.\n\n- Підписати інсталятор\n- Показати панель записів у середу\n- Надіслати картинки заздалегідь"
            } else {
                "## Summary\n\nThe week is set: **release first**, then the docs.\n\n- Sign the installer\n- Show the recordings panel on Wednesday\n- Send pictures before that"
            };
            sample.summary = Some(Made { text: text.into(), source });
        }
        _ => return Err(format!("unknown render state '{state}'")),
    }
    let mut page = RecordingsPage::new(Box::new(sample), settings, None);
    match state {
        "menu" => page.apply(Do::Menu(Some(Menu::More))),
        "options" => page.apply(Do::Options),
        "consent" => page.apply(Do::Ask(SummaryKind::Summary)),
        "summary" | "anonymized" => page.apply(Do::Show(Tab::Answer(SummaryKind::Summary))),
        _ => {}
    }
    Ok(page)
}

/// `--render recordings out.png [light|midnight] [uk] [scale=1.5] [size=480x420] [state=...]`.
pub fn render(path: &Path, options: &[String]) -> Result<(), String> {
    let mut scale = 1.0f32;
    let mut size = (crate::shell::chat::view::WIDTH, crate::shell::chat::view::HEIGHT);
    let mut state = "";
    let mut settings = Settings { follow_windows_theme: false, ..Settings::default() };
    for option in options {
        match option.split_once('=').unwrap_or((option, "")) {
            ("light", _) => settings.theme = "light".into(),
            ("midnight", _) => settings.theme = "midnight".into(),
            ("uk", _) => settings.language = "uk".into(),
            ("state", value) => state = value,
            ("scale", value) => {
                scale = value.parse().map_err(|_| "invalid render scale")?;
                if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
                    return Err("render scale must be between 0.5 and 4".into());
                }
            }
            ("size", value) => {
                let parsed = value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                size = parsed
                    .filter(|(w, h): &(f32, f32)| (320.0..=4000.0).contains(w) && (240.0..=3000.0).contains(h))
                    .ok_or("invalid render size")?;
            }
            _ => return Err(format!("unknown render option '{option}'")),
        }
    }
    let uk = settings.language == "uk";
    set_language(if uk { Language::Uk } else { Language::En });
    let theme = crate::shell::services::theme_of(&settings);
    let page = page(state, settings, uk)?;
    crate::shell::render::render_chat_recordings(path, &theme, scale, size, page)
}
