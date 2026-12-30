//! Logic of the recordings panel and the call offer. No Windows here.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{i18n::tr, privacy::cloud_provider, provider_chain, settings::Settings};

/// Told when a transcript is ready.
pub const TRANSCRIBED: &str = "Transcription finished: {title}";

/// Whether a message of the recorder is worth a notification: the recorder's own panel shows the
/// microphone note, and an open chat shows the finished transcript.
pub fn recorder_message_due(text: &str, chat_open: bool) -> bool {
    let transcribed = tr(TRANSCRIBED).split('{').next().is_some_and(|start| text.starts_with(start));
    text != tr(crate::voice::MIC_FALLBACK_NOTE) && !(chat_open && transcribed)
}

/// Lifecycle state of a recording shown in the recordings list and detail view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecStatus {
    Recording,
    Paused,
    Transcribing,
    #[default]
    Done,
    Interrupted,
    Failed,
}

/// A speaker track shown and editable in the recordings window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Speaker {
    pub id: String,
    pub label: String,
}

/// One row of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rec {
    pub id: String,
    pub title: String,
    pub started_ms: i64,
    /// Local date and time, ready to show.
    pub date: String,
    pub duration_ms: i64,
    pub has_audio: bool,
    /// Recording or being transcribed: it cannot be changed.
    pub busy: bool,
    pub status: RecStatus,
    pub percent: u32,
    pub live_lagging: bool,
    pub mic_quiet: bool,
    pub notes: Vec<String>,
    pub error: String,
    pub speakers: Vec<Speaker>,
}

/// Counts shown after importing recordings from old Echo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub imported: usize,
    pub skipped: usize,
}

impl ImportCounts {
    pub fn from_counts(imported: usize, skipped_existing: usize, skipped_invalid: usize) -> Self {
        Self { imported, skipped: skipped_existing + skipped_invalid }
    }

    pub fn summary_line(self) -> String {
        crate::i18n::tr_args(
            "{imported} imported, {skipped} skipped",
            &[("imported", &self.imported.to_string()), ("skipped", &self.skipped.to_string())],
        )
    }
}

/// Seconds the local clock is ahead of UTC, rounded to 15-minute timezones.
pub fn zone_secs_from_local(utc_secs: i64, local_hour: u16, local_min: u16) -> i64 {
    let utc_min = utc_secs.rem_euclid(86_400) / 60;
    let diff = (i64::from(local_hour) * 60 + i64::from(local_min) - utc_min + 720).rem_euclid(1440) - 720;
    (diff + 7).div_euclid(15) * 15 * 60
}

pub fn duration_text(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Default)]
pub struct ListModel {
    items: Vec<Rec>,
    selected: Option<usize>,
}

impl ListModel {
    /// Newest first. The selection follows its recording; if that one is gone, the row that
    /// took its place is selected.
    pub fn set(&mut self, mut items: Vec<Rec>) {
        items.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then_with(|| b.id.cmp(&a.id)));
        let old = self.selected().map(|r| r.id.clone());
        let at = self.selected.unwrap_or(0);
        self.selected = old
            .and_then(|id| items.iter().position(|r| r.id == id))
            .or_else(|| items.len().checked_sub(1).map(|last| at.min(last)));
        self.items = items;
    }

    pub fn items(&self) -> &[Rec] {
        &self.items
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected(&self) -> Option<&Rec> {
        self.items.get(self.selected?)
    }

    pub fn select(&mut self, i: usize) {
        if i < self.items.len() {
            self.selected = Some(i);
        }
    }
}

/// Ages after which audio is deleted; 0 keeps it forever. Same choices as in Settings.
pub const KEEP_DAYS: [i32; 4] = [0, 7, 30, 365];

pub fn next_keep_days(days: i32) -> i32 {
    KEEP_DAYS.into_iter().find(|&d| d > days).unwrap_or(0)
}

/// How long an unanswered offer to record a call stays on screen.
pub const OFFER_FOR: Duration = Duration::from_secs(60);

/// The offer to record a call: at most one at a time. `now` is any monotonic time.
#[derive(Default)]
pub struct CallOffer {
    open: Option<(String, Duration)>,
}

impl CallOffer {
    /// Returns false if the same offer is already on screen.
    pub fn offer(&mut self, app: &str, now: Duration) -> bool {
        if self.app() == Some(app) {
            return false;
        }
        self.open = Some((app.to_string(), now + OFFER_FOR));
        true
    }

    pub fn app(&self) -> Option<&str> {
        self.open.as_ref().map(|(app, _)| app.as_str())
    }

    pub fn accept(&mut self) -> Option<String> {
        self.open.take().map(|(app, _)| app)
    }

    pub fn dismiss(&mut self) {
        self.open = None;
    }

    /// True when the offer just ran out.
    pub fn expire(&mut self, now: Duration) -> bool {
        let over = self.open.as_ref().is_some_and(|(_, until)| now >= *until);
        if over {
            self.open = None;
        }
        over
    }

    pub fn remaining(&self, now: Duration) -> Option<Duration> {
        self.open.as_ref().map(|(_, until)| until.saturating_sub(now))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SummaryKind {
    Summary,
    Spec,
}

impl SummaryKind {
    pub fn id(self) -> &'static str {
        match self {
            SummaryKind::Summary => "summary",
            SummaryKind::Spec => "spec",
        }
    }

    /// The word the prompt builder turns into the full task.
    pub fn task(self) -> &'static str {
        match self {
            SummaryKind::Summary => "summary",
            SummaryKind::Spec => "spec",
        }
    }
}

/// Stable 64-bit FNV-1a over everything that changes the answer: a new transcript or
/// language asks the model again.
pub fn cache_key(kind: SummaryKind, lang: &str, transcript: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for part in [kind.id(), lang, transcript] {
        for byte in part.bytes().chain([0]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn cache_file(dir: &Path, kind: SummaryKind) -> PathBuf {
    dir.join(format!("{}.md", kind.id()))
}

/// What the model that made an answer has seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The transcript as it is, maybe in the cloud. Also every answer saved before this was noted.
    #[default]
    Plain,
    /// No plain text left this PC.
    Local,
    /// The answer comes from a transcript with the names replaced.
    Anonymized,
}

impl Source {
    fn mark(self) -> &'static str {
        match self {
            Source::Plain => "",
            Source::Local => "local ",
            Source::Anonymized => "anonymized ",
        }
    }
}

/// A summary or a spec.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    pub text: String,
    pub source: Source,
}

/// Whether summaries and specs are anonymized: the switch of the recordings, or the general
/// setting until the switch was used.
pub fn anonymize(s: &Settings) -> bool {
    s.recorder_anonymize.unwrap_or(s.privacy_anonymize)
}

/// Whether the provider or one of its fallbacks is in the cloud.
pub fn may_reach_cloud(s: &Settings) -> bool {
    provider_chain::names(&s.ai_provider, &s.fallback_provider, s.enable_offline_fallback)
        .into_iter()
        .any(cloud_provider)
}

/// The saved answer was made without the protection that is on now.
pub fn needs_remake(s: &Settings, made: &Made) -> bool {
    made.source == Source::Plain && anonymize(s) && may_reach_cloud(s)
}

/// The cached answer in the recording's folder, if it was made from the same input.
pub fn read_cached(dir: &Path, kind: SummaryKind, key: &str) -> Option<Made> {
    let text = std::fs::read_to_string(cache_file(dir, kind)).ok()?;
    let (head, body) = text.split_once('\n')?;
    let mark = head.strip_prefix(&format!("<!-- {key} "))?.strip_suffix("-->")?;
    let source = [Source::Plain, Source::Local, Source::Anonymized].into_iter().find(|s| s.mark() == mark)?;
    Some(Made { text: body.to_string(), source })
}

pub fn write_cached(dir: &Path, kind: SummaryKind, key: &str, made: &Made) -> io::Result<()> {
    let file = cache_file(dir, kind);
    let temp = file.with_extension("tmp");
    std::fs::write(&temp, format!("<!-- {key} {}-->\n{}", made.source.mark(), made.text))?;
    std::fs::rename(temp, file)
}

/// A title as a Windows file name (without extension).
pub fn file_name(title: &str) -> String {
    let name: String =
        title.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '-' } else { c }).take(80).collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "recording".into()
    } else {
        name.into()
    }
}

/// The transcript as markdown: a paragraph per turn. Model and speech text is data, so
/// characters that would start markdown blocks or links are escaped.
pub fn transcript_markdown(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        // A leading "[time]" becomes bold: escaped brackets would read as a formula.
        let line = match line.strip_prefix('[').and_then(|l| l.split_once("] ")) {
            Some((time, rest)) if time.chars().all(|c| c.is_ascii_digit() || c == ':') => {
                out.push_str(&format!("**{time}** "));
                rest
            }
            _ => line,
        };
        for c in line.chars() {
            if "\\`*_[]<>#|$".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
        out.push_str("\n\n");
    }
    out
}

/// What goes into an exported file.
pub fn report(title: &str, sections: &[(&str, &str)]) -> String {
    let mut out = format!("# {title}\n");
    for (heading, body) in sections {
        if !body.trim().is_empty() {
            out.push_str(&format!("\n## {heading}\n\n{}\n", body.trim_end()));
        }
    }
    out
}

/// Matches old Echo `configureRecorder`: live draft runs when `recorder_live` is enabled and
/// either Parakeet (CPU/GPU) or an NVIDIA GPU (Whisper) is available.
pub fn live_draft_allowed(recorder_live: bool, stt_engine: &str, has_nvidia_gpu: bool) -> (bool, bool) {
    let supported = stt_engine == "parakeet" || has_nvidia_gpu;
    (recorder_live && supported, recorder_live && !supported)
}

/// A draft or final transcript utterance associated with a track (`"mic"` or `"system"`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftSegment {
    pub track: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// Utterances of one speaker closer than this read as one turn, as in Echo 0.50.
pub const MERGE_GAP_MS: i64 = 2000;

/// Segments in time order, neighbours of one speaker joined.
pub fn merge_turns(segments: &[DraftSegment]) -> Vec<DraftSegment> {
    let mut sorted: Vec<&DraftSegment> = segments.iter().collect();
    sorted.sort_by_key(|s| s.start_ms);
    let mut turns: Vec<DraftSegment> = Vec::new();
    for s in sorted {
        match turns.last_mut() {
            Some(last) if last.track == s.track && s.start_ms - last.end_ms < MERGE_GAP_MS => {
                last.text = format!("{} {}", last.text, s.text).trim().to_string();
                last.end_ms = last.end_ms.max(s.end_ms);
            }
            _ => turns.push(s.clone()),
        }
    }
    turns
}

/// `00:01:05`, the timestamp column of a transcript.
pub fn clock_text(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Formats up to the last `limit` draft segments as `"{speaker}: {text}"`.
pub fn recent_draft_lines(segments: &[DraftSegment], speakers: &[Speaker], limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let start = segments.len().saturating_sub(limit);
    segments[start..]
        .iter()
        .map(|s| {
            let label = speakers
                .iter()
                .find(|sp| sp.id == s.track && !sp.label.is_empty())
                .map(|sp| sp.label.as_str())
                .unwrap_or_else(|| {
                    if s.track == "mic" {
                        crate::i18n::tr("Me")
                    } else {
                        crate::i18n::tr("Speaker")
                    }
                });
            format!("{label}: {}", s.text)
        })
        .collect()
}

/// Heading and footer around a draft transcript; `None` once it is (or should be) final.
pub fn draft_chrome(status: RecStatus, has_text: bool) -> Option<(&'static str, &'static str)> {
    match status {
        RecStatus::Recording | RecStatus::Paused => Some((
            crate::i18n::tr("Live draft"),
            crate::i18n::tr("Full transcript with timestamps will appear after stopping."),
        )),
        RecStatus::Transcribing if has_text => Some((
            crate::i18n::tr("Draft · will be replaced by full transcript"),
            crate::i18n::tr("Summary and Spec will appear once the transcript is ready."),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_is_not_a_second_copy() {
        let done = crate::i18n::tr_args(TRANSCRIBED, &[("title", "Standup")]);
        assert!(recorder_message_due(&done, false) && !recorder_message_due(&done, true));
        assert!(recorder_message_due(tr("Call ended — recording stopped, transcribing"), true));
        assert!(!recorder_message_due(tr(crate::voice::MIC_FALLBACK_NOTE), false));
    }

    fn rec(id: &str, started_ms: i64) -> Rec {
        Rec { id: id.into(), started_ms, ..Rec::default() }
    }

    #[test]
    fn list_is_newest_first_and_keeps_selection() {
        let mut list = ListModel::default();
        list.set(vec![rec("a", 1), rec("b", 2), rec("c", 3)]);
        assert_eq!(list.selected().unwrap().id, "c");
        list.select(1);
        list.set(vec![rec("a", 1), rec("b", 2), rec("c", 3), rec("d", 4)]);
        assert_eq!(list.selected().unwrap().id, "b");
        list.set(vec![rec("a", 1), rec("c", 3), rec("d", 4)]);
        assert_eq!(list.selected().unwrap().id, "a");
        list.set(Vec::new());
        assert!(list.selected().is_none());
    }

    #[test]
    fn keep_days_cycle() {
        assert_eq!(next_keep_days(0), 7);
        assert_eq!(next_keep_days(30), 365);
        assert_eq!(next_keep_days(365), 0);
        assert_eq!(next_keep_days(10), 30);
    }

    #[test]
    fn call_offer_expires_and_is_taken_once() {
        let mut offer = CallOffer::default();
        let t = Duration::from_secs;
        assert!(offer.offer("Zoom", t(0)));
        assert!(!offer.offer("Zoom", t(1)));
        assert!(!offer.expire(t(59)));
        assert!(offer.expire(t(60)));
        assert_eq!(offer.accept(), None);
        offer.offer("Teams", t(70));
        assert_eq!(offer.accept().as_deref(), Some("Teams"));
        assert_eq!(offer.app(), None);
        offer.offer("Telegram", t(80));
        offer.dismiss();
        assert_eq!(offer.remaining(t(81)), None);
    }

    #[test]
    fn cache_is_used_only_for_the_same_input() {
        let dir = std::env::temp_dir().join(format!("echo-rec-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = cache_key(SummaryKind::Summary, "en", "hello");
        assert_ne!(key, cache_key(SummaryKind::Spec, "en", "hello"));
        assert_ne!(key, cache_key(SummaryKind::Summary, "uk", "hello"));
        assert_ne!(key, cache_key(SummaryKind::Summary, "en", "hello!"));
        for source in [Source::Local, Source::Anonymized, Source::Plain] {
            let made = Made { text: "# Notes\nline".into(), source };
            write_cached(&dir, SummaryKind::Summary, &key, &made).unwrap();
            assert_eq!(read_cached(&dir, SummaryKind::Summary, &key), Some(made));
        }
        // The file of an earlier version is still read.
        let file = std::fs::read_to_string(dir.join("summary.md")).unwrap();
        assert_eq!(file, format!("<!-- {key} -->\n# Notes\nline"));
        assert_eq!(read_cached(&dir, SummaryKind::Summary, "other"), None);
        assert_eq!(read_cached(&dir, SummaryKind::Spec, &key), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_switch_of_the_recordings_wins_over_the_general_setting() {
        let s = |own, general, provider: &str, fallback: &str| Settings {
            recorder_anonymize: own,
            privacy_anonymize: general,
            ai_provider: provider.into(),
            fallback_provider: fallback.into(),
            ..Settings::default()
        };
        assert!(anonymize(&s(None, true, "gemini", "local")) && !anonymize(&s(None, false, "gemini", "local")));
        assert!(anonymize(&s(Some(true), false, "gemini", "local")));
        assert!(!anonymize(&s(Some(false), true, "gemini", "local")));

        assert!(may_reach_cloud(&s(None, false, "gemini", "local")));
        assert!(may_reach_cloud(&s(None, false, "ollama", "claude")));
        assert!(!may_reach_cloud(&s(None, false, "ollama", "local")));
        let alone = Settings { enable_offline_fallback: false, ..s(None, false, "ollama", "claude") };
        assert!(!may_reach_cloud(&alone));

        let made = |source| Made { text: "x".into(), source };
        let on = s(Some(true), false, "gemini", "local");
        assert!(needs_remake(&on, &made(Source::Plain)));
        assert!(!needs_remake(&on, &made(Source::Local)) && !needs_remake(&on, &made(Source::Anonymized)));
        assert!(!needs_remake(&s(None, false, "gemini", "local"), &made(Source::Plain)));
        assert!(!needs_remake(&s(Some(true), false, "ollama", "local"), &made(Source::Plain)));
    }

    #[test]
    fn names_and_report() {
        assert_eq!(file_name("a/b: c?."), "a-b- c-");
        assert_eq!(file_name(" .. "), "recording");
        assert_eq!(duration_text(3_723_000), "1:02:03");
        assert_eq!(duration_text(65_000), "1:05");
        assert_eq!(transcript_markdown("[00:01] Me: *x*"), "**00:01** Me: \\*x\\*\n\n");
        assert_eq!(report("T", &[("A", "x\n"), ("B", " ")]), "# T\n\n## A\n\nx\n");
    }

    #[test]
    fn import_counts_and_timezone_offset() {
        let counts = ImportCounts::from_counts(2, 3, 1);
        assert_eq!(counts.imported, 2);
        assert_eq!(counts.skipped, 4);
        assert_eq!(counts.summary_line(), "2 imported, 4 skipped");
        assert_eq!(ImportCounts::default().summary_line(), "0 imported, 0 skipped");

        assert_eq!(zone_secs_from_local(84_600, 1, 30), 7200);
        assert_eq!(zone_secs_from_local(3_600, 20, 0), -18_000);
        assert_eq!(zone_secs_from_local(43_200, 17, 30), 19_800);
        assert_eq!(zone_secs_from_local(43_200, 12, 0), 0);
    }

    #[test]
    fn live_draft_allowed_matches_old_echo_gpu_rules() {
        assert_eq!(live_draft_allowed(false, "parakeet", true), (false, false));
        assert_eq!(live_draft_allowed(true, "parakeet", false), (true, false));
        assert_eq!(live_draft_allowed(true, "whisper-turbo", false), (false, true));
        assert_eq!(live_draft_allowed(true, "whisper-turbo", true), (true, false));
    }

    #[test]
    fn turns_join_one_speaker_across_short_pauses() {
        let seg = |track: &str, start_ms, end_ms, text: &str| DraftSegment {
            track: track.into(),
            start_ms,
            end_ms,
            text: text.into(),
        };
        let turns = merge_turns(&[
            seg("system", 9000, 9900, "other"),
            seg("mic", 0, 1000, "one"),
            seg("mic", 2999, 4000, "two"),
            seg("mic", 6000, 7000, "after a pause"),
        ]);
        let shown: Vec<_> = turns.iter().map(|t| (t.track.as_str(), t.start_ms, t.end_ms, t.text.as_str())).collect();
        assert_eq!(
            shown,
            [("mic", 0, 4000, "one two"), ("mic", 6000, 7000, "after a pause"), ("system", 9000, 9900, "other")]
        );
        assert!(merge_turns(&[]).is_empty());
        assert_eq!(clock_text(3_723_000), "01:02:03");
    }

    #[test]
    fn draft_chrome_follows_the_status() {
        assert_eq!(draft_chrome(RecStatus::Recording, false).map(|c| c.0), Some("Live draft"));
        assert_eq!(
            draft_chrome(RecStatus::Transcribing, true).map(|c| c.0),
            Some("Draft · will be replaced by full transcript")
        );
        assert_eq!(draft_chrome(RecStatus::Transcribing, false), None);
        assert_eq!(draft_chrome(RecStatus::Done, true), None);
    }

    #[test]
    fn draft_lines_show_the_last_two_with_speakers() {
        let seg = |track: &str, text: &str| DraftSegment { track: track.into(), text: text.into(), ..Default::default() };
        let segs = [seg("mic", "old"), seg("mic", "First"), seg("system", "Later")];
        assert_eq!(recent_draft_lines(&segs, &[], 2), ["Me: First", "Speaker: Later"]);
        assert!(recent_draft_lines(&segs, &[], 0).is_empty());
    }
}

/// The text behind [`transcript_markdown`]: what a recording's chat card holds, for a model
/// and for masking when the recording's files are gone.
pub fn plain_transcript(markdown: &str) -> String {
    let mut out = String::new();
    for line in markdown.lines().filter(|l| !l.trim().is_empty()) {
        let line = match line.strip_prefix("**").and_then(|l| l.split_once("** ")) {
            Some((time, rest)) => {
                out.push_str(&format!("[{time}] "));
                rest
            }
            None => line,
        };
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match chars.peek() {
                Some(&next) if c == '\\' && "\\`*_[]<>#|$".contains(next) => {
                    out.push(next);
                    chars.next();
                }
                _ => out.push(c),
            }
        }
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// The questions and answers of a recording's chat: no card, no failed exchange.
pub fn qa_history(history: &[crate::chat::ChatMessage]) -> Vec<crate::chat::ChatMessage> {
    let mut out: Vec<crate::chat::ChatMessage> = Vec::new();
    for m in history {
        if m.kind == "error" {
            if out.last().is_some_and(|last| last.role == "user") {
                out.pop();
            }
        } else if m.kind != "recording" && m.widget_type != "recording" && matches!(m.role.as_str(), "user" | "assistant") {
            out.push(m.clone());
        }
    }
    out
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use crate::chat::ChatMessage;

    #[test]
    fn the_card_reads_back_as_the_transcript() {
        let text = "[00:00:04] Me: mail john_doe@example.com [now] *please*\n[00:00:09] Speaker: a\\b";
        assert_eq!(plain_transcript(&transcript_markdown(text)), text);
    }

    #[test]
    fn failed_exchanges_and_the_card_are_not_history() {
        let m = |role: &str, kind: &str| ChatMessage { role: role.into(), kind: kind.into(), ..Default::default() };
        let history = [m("assistant", "recording"), m("user", "text"), m("assistant", "text"), m("user", "text"), m("assistant", "error")];
        assert_eq!(qa_history(&history).len(), 2);
    }
}
