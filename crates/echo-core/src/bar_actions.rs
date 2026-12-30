//! Logic of the bar's action widgets: which ones the layout asks for and how many
//! fit, the music session to show, and what the timer and recorder chips say.

use std::time::Duration;

use serde_json::Value;

use crate::commands::timers::{Phase, TimerState};
use crate::i18n::tr;
use crate::settings::BarLayout;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKind {
    Music,
    Start,
    Files,
    Terminal,
    Aliases,
    Recorder,
    Timer,
    /// Index into [`shortcuts`].
    Shortcut(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionItem {
    pub kind: ActionKind,
    pub variant: String,
}

/// A user file pinned to the bar (`items.pinned.custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub name: String,
    pub path: String,
}

pub const MAX_SHORTCUTS: usize = 24;

pub fn shortcuts(layout: &BarLayout) -> Vec<Shortcut> {
    let list = layout.items.get("pinned").and_then(|p| p.get("custom")).and_then(Value::as_array);
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    list.into_iter()
        .flatten()
        .filter_map(|v| Some(Shortcut { name: text(v, "name")?, path: text(v, "path")? }))
        .take(MAX_SHORTCUTS)
        .collect()
}

/// The action widgets in layout order; shortcuts stand where the pinned apps are.
pub fn action_items(layout: &BarLayout) -> Vec<ActionItem> {
    let count = shortcuts(layout).len();
    let mut out = Vec::new();
    for e in layout.entries.iter().filter(|e| e.r#type == "widget") {
        let kind = match e.id.as_str() {
            "music" => ActionKind::Music,
            "start" => ActionKind::Start,
            "filesearch" => ActionKind::Files,
            "terminal" => ActionKind::Terminal,
            "aliases" => ActionKind::Aliases,
            "recorder" => ActionKind::Recorder,
            "timer" => ActionKind::Timer,
            "pinned" => {
                out.extend((0..count).map(|i| ActionItem { kind: ActionKind::Shortcut(i), variant: String::new() }));
                continue;
            }
            _ => continue,
        };
        out.push(ActionItem { kind, variant: e.variant.clone() });
    }
    out
}

/// Width of a widget along the bar, DIPs. `compact` is a vertical or short bar.
pub fn item_width(item: &ActionItem, compact: bool) -> f32 {
    const ICON: f32 = 36.0;
    if compact {
        return ICON;
    }
    match (item.kind, item.variant.as_str()) {
        (ActionKind::Music, "mini") => 62.0,
        (ActionKind::Music, "compact") => 176.0,
        (ActionKind::Music, _) => 273.0,
        (ActionKind::Timer, _) => 44.0,
        (ActionKind::Recorder, "icon") => ICON,
        (ActionKind::Recorder, _) => 58.0,
        (ActionKind::Aliases, "row") => 4.0 * 34.0,
        _ => ICON,
    }
}

/// Least important goes first when the bar is short.
fn rank(kind: ActionKind) -> u8 {
    match kind {
        ActionKind::Start => 0,
        ActionKind::Timer => 1,
        ActionKind::Music => 2,
        ActionKind::Recorder => 3,
        ActionKind::Files => 4,
        ActionKind::Aliases => 5,
        ActionKind::Terminal => 6,
        ActionKind::Shortcut(_) => 7,
    }
}

/// The items that fit into `available` DIPs, with their widths: wide ones shrink to their
/// compact form first, then the least important are dropped.
pub fn fit(items: &[ActionItem], gap: f32, available: f32, compact: bool) -> Vec<(ActionItem, f32)> {
    let mut out: Vec<(ActionItem, f32)> = items.iter().map(|i| (i.clone(), item_width(i, compact))).collect();
    let total = |v: &[(ActionItem, f32)]| v.iter().map(|(_, w)| w + gap).sum::<f32>();
    for (from, to) in [("full", "compact"), ("compact", "mini"), ("row", "button")] {
        if total(&out) <= available {
            return out;
        }
        for (item, width) in &mut out {
            if item.variant == from || (from == "full" && item.kind == ActionKind::Music && item.variant.is_empty()) {
                item.variant = to.into();
                *width = item_width(item, compact);
            }
        }
    }
    while total(&out) > available {
        let Some(worst) = out.iter().enumerate().max_by_key(|(i, (item, _))| (rank(item.kind), *i)).map(|(i, _)| i)
        else {
            break;
        };
        out.remove(worst);
    }
    out
}

// ---- music ----

/// One system media session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaState {
    pub title: String,
    pub artist: String,
    pub app_id: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
    /// Windows' own "current session".
    pub current: bool,
    /// Played share of the track in permille, in whole percents.
    pub progress: Option<u16>,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    /// The player lets the position be changed.
    pub can_seek: bool,
}

pub fn media_progress(base_ms: u64, duration_ms: u64, playing: bool, elapsed_ms: u64) -> Option<f32> {
    if duration_ms == 0 {
        return None;
    }
    let pos = if playing { base_ms.saturating_add(elapsed_ms).min(duration_ms) } else { base_ms.min(duration_ms) };
    Some((pos as f64 / duration_ms as f64).clamp(0.0, 1.0) as f32)
}

pub fn media_progress_stepped(base_ms: u64, duration_ms: u64, playing: bool, elapsed_ms: u64) -> Option<f32> {
    let stepped_ms = (elapsed_ms / 1000) * 1000;
    media_progress(base_ms, duration_ms, playing, stepped_ms)
}

/// The position under the pointer at `x` on a progress line starting at `left`.
pub fn seek_at(x: f32, left: f32, width: f32, duration_ms: u64) -> u64 {
    if width <= 0.0 {
        return 0;
    }
    (f64::from(((x - left) / width).clamp(0.0, 1.0)) * duration_ms as f64).round() as u64
}

/// A progress line under a drag, in the pointer's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeekLine {
    pub left: f32,
    pub width: f32,
    pub duration_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekInput {
    Press,
    /// `down`: the button is still held.
    Move {
        down: bool,
    },
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekStep {
    /// Shown, not sent.
    Preview(u64),
    Seek(u64),
}

/// A press on a line starts the drag, moves follow it anywhere, and letting go seeks once. A
/// move without the button ends a drag whose release never arrived.
pub fn seek_drag(drag: &mut Option<SeekLine>, input: SeekInput, under: Option<SeekLine>, x: f32) -> Option<SeekStep> {
    if input == SeekInput::Press {
        *drag = under;
    }
    let line = (*drag)?;
    let at = seek_at(x, line.left, line.width, line.duration_ms);
    if matches!(input, SeekInput::Release | SeekInput::Move { down: false }) {
        *drag = None;
        return Some(SeekStep::Seek(at));
    }
    Some(SeekStep::Preview(at))
}

/// Arrows move five seconds, Home and End go to the ends.
pub fn seek_step(position_ms: u64, duration_ms: u64, forward: bool) -> u64 {
    const STEP: u64 = 5_000;
    if forward {
        position_ms.saturating_add(STEP).min(duration_ms)
    } else {
        position_ms.saturating_sub(STEP)
    }
}

/// `1:05`, `1:02:05`.
pub fn track_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn should_tick_media(playing: bool, bar_visible: bool, duration_ms: u64, base_ms: u64, elapsed_ms: u64) -> bool {
    playing && bar_visible && duration_ms > 0 && base_ms.saturating_add(elapsed_ms) < duration_ms
}

pub fn next_media_wake(
    playing: bool,
    bar_visible: bool,
    duration_ms: u64,
    base_ms: u64,
    elapsed_ms: u64,
) -> Option<Duration> {
    if !should_tick_media(playing, bar_visible, duration_ms, base_ms, elapsed_ms) {
        return None;
    }
    let rem_ms = 1000 - (elapsed_ms % 1000);
    Some(Duration::from_millis(rem_ms.max(1)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    /// To this position from the start of the track, ms.
    Seek(u64),
}

/// Where sessions come from (GSMTC on Windows, a fake in tests).
pub trait MediaSessions {
    fn sessions(&mut self) -> Vec<MediaState>;
    /// Sends a command to the session of this app.
    fn command(&mut self, app_id: &str, command: MediaCommand);
}

/// The session to show: a playing one before a paused one, then Windows' current one.
pub fn resolve_session(sessions: &[MediaState]) -> Option<&MediaState> {
    sessions.iter().rev().max_by_key(|s| (s.playing, s.current))
}

/// Sends a command to the session that is shown, if it allows it.
pub fn run_media_command(port: &mut dyn MediaSessions, command: MediaCommand) {
    let sessions = port.sessions();
    let Some(s) = resolve_session(&sessions) else {
        return;
    };
    let allowed = match command {
        MediaCommand::PlayPause => s.can_play_pause,
        MediaCommand::Next => s.can_next,
        MediaCommand::Previous => s.can_prev,
        MediaCommand::Seek(_) => s.can_seek,
    };
    if allowed {
        port.command(&s.app_id, command);
    }
}

/// The window group that belongs to a player: `(aumid, exe_path)` per group. Exact identity
/// wins over the program's file name, which wins over a substring.
pub fn match_player(app_id: &str, groups: &[(&str, &str)]) -> Option<usize> {
    let id = app_id.trim().to_lowercase();
    if id.is_empty() {
        return None;
    }
    let stem = id.strip_suffix(".exe").unwrap_or(&id);
    for tier in 0..3 {
        let found = groups.iter().position(|(aumid, exe)| {
            let aumid = aumid.to_lowercase();
            let exe = exe.rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
            match tier {
                0 => aumid == id,
                1 => exe == id || exe == format!("{id}.exe"),
                _ => stem.len() >= 3 && (aumid.contains(stem) || exe.contains(stem)),
            }
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

pub fn match_player_window(
    app_id: &str,
    media_title: &str,
    groups: &[crate::apps::AppGroup],
    foreground: crate::apps::WindowId,
) -> Option<(usize, crate::apps::WindowId)> {
    let ids: Vec<(&str, &str)> =
        groups.iter().map(|g| (g.identity.aumid.as_str(), g.identity.exe_path.as_str())).collect();
    let idx = match_player(app_id, &ids)?;
    let group = &groups[idx];
    let by_title = (!media_title.trim().is_empty())
        .then(|| {
            let needle = media_title.trim().to_lowercase();
            group.windows.iter().find(|w| w.title.to_lowercase().contains(&needle)).map(|w| w.id)
        })
        .flatten();
    let by_fg = group.windows.iter().find(|w| w.id == foreground).map(|w| w.id);
    let win_id = by_title.or(by_fg).or_else(|| group.windows.first().map(|w| w.id))?;
    Some((idx, win_id))
}

// ---- timer ----

/// `mm:ss`, or `h:mm:ss` from an hour; rounds up, so zero shows only at the end.
pub fn countdown(ms: i64) -> String {
    let sec = (ms.max(0) + 999) / 1000;
    let (h, m, s) = (sec / 3600, (sec % 3600) / 60, sec % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Stopwatch time: whole seconds that have passed.
pub fn elapsed_text(ms: i64) -> String {
    countdown(ms.max(0) / 1000 * 1000)
}

pub fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Work => tr("Pomodoro"),
        Phase::ShortBreak => tr("Break"),
        Phase::LongBreak => tr("Long break"),
    }
}

/// Filled dots of the four-step cycle.
pub fn cycle_step(completed: u32, every: u32) -> u32 {
    completed % every.max(1)
}

/// The time on the timer chip; `None` shows the icon. The widget's variant decides what
/// counts: `stopwatch`, else the soonest timer or the pomodoro.
pub fn chip_text(state: &TimerState, variant: &str, now_ms: i64) -> Option<String> {
    if variant == "stopwatch" {
        let elapsed = state.stopwatch().elapsed_ms(now_ms);
        return (elapsed > 0).then(|| elapsed_text(elapsed));
    }
    let timer = state.timers().first().map(|t| t.expires_ms - now_ms);
    let pomodoro = state.pomodoro_status(now_ms).map(|p| p.remaining_ms);
    match (timer, pomodoro) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
    .map(countdown)
}

/// When the loop must wake for timers. Hidden: only at the next deadline. Visible: also
/// when a shown second changes. `None` lets it sleep.
pub fn next_wake(state: &TimerState, now_ms: i64, visible: bool) -> Option<Duration> {
    let mut wake = state.next_deadline().map(|at| (at - now_ms).max(0));
    if visible {
        let mut second = |ms: i64| wake = Some(wake.map_or(ms, |w| w.min(ms)));
        let running = state.pomodoro().filter(|p| p.paused_remaining_ms.is_none()).map(|p| p.phase_end_ms);
        for end in state.timers().iter().map(|t| t.expires_ms).chain(running) {
            // Countdown text changes when the remaining time crosses a whole second.
            second((end - now_ms - 1).max(0) % 1000 + 1);
        }
        if state.stopwatch().running {
            second(1000 - state.stopwatch().elapsed_ms(now_ms) % 1000);
        }
    }
    wake.map(|ms| Duration::from_millis(ms as u64))
}

// ---- recorder ----

/// How long "Ready" stays after a transcript arrives.
pub const RECORDER_DONE_FOR: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecorderChip {
    #[default]
    Idle,
    Recording {
        secs: u64,
    },
    Paused {
        secs: u64,
    },
    Transcribing {
        percent: u8,
    },
    Done,
}

impl RecorderChip {
    pub fn text(self) -> Option<String> {
        match self {
            RecorderChip::Idle => None,
            RecorderChip::Recording { secs } | RecorderChip::Paused { secs } => Some(countdown(secs as i64 * 1000)),
            RecorderChip::Transcribing { percent } => Some(format!("{percent} %")),
            RecorderChip::Done => Some(tr("Ready").into()),
        }
    }

    /// Accessible name and tooltip.
    pub fn name(self) -> String {
        let state = match self {
            RecorderChip::Idle => return tr("Recorder").into(),
            RecorderChip::Recording { .. } => tr("recording"),
            RecorderChip::Paused { .. } => tr("paused"),
            RecorderChip::Transcribing { .. } => tr("transcribing"),
            RecorderChip::Done => tr("transcript ready"),
        };
        format!("{}: {state}", tr("Recorder"))
    }
}

pub fn percent(progress: f64) -> u8 {
    if progress.is_finite() {
        (progress.clamp(0.0, 1.0) * 100.0).round() as u8
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::timers::PomodoroSettings;
    use crate::settings::BarEntry;

    fn layout(ids: &[(&str, &str)]) -> BarLayout {
        BarLayout {
            entries: ids
                .iter()
                .map(|(id, variant)| BarEntry {
                    id: (*id).into(),
                    r#type: "widget".into(),
                    variant: (*variant).into(),
                    ..BarEntry::default()
                })
                .collect(),
            ..BarLayout::default()
        }
    }

    #[test]
    fn items_follow_the_layout_and_shortcuts_stand_with_pinned() {
        let mut l = layout(&[("music", "full"), ("pinned", ""), ("echo", ""), ("start", ""), ("clock", "")]);
        l.items.insert(
            "pinned".into(),
            [("custom".to_string(), serde_json::json!([{"path": "C:/a.txt", "name": "A"}, {"path": ""}, 5]))].into(),
        );
        let kinds: Vec<_> = action_items(&l).iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [ActionKind::Music, ActionKind::Shortcut(0), ActionKind::Start]);
        assert_eq!(shortcuts(&l)[0].name, "A");
    }

    #[test]
    fn fit_shrinks_music_then_drops_the_least_important() {
        let l = layout(&[("music", "full"), ("start", ""), ("terminal", ""), ("timer", "pomodoro")]);
        let items = action_items(&l);
        let wide = fit(&items, 6.0, 1000.0, false);
        assert_eq!((wide.len(), wide[0].1), (4, 273.0));
        let mid = fit(&items, 6.0, 260.0, false);
        assert_eq!((mid.len(), mid[0].0.variant.as_str()), (4, "mini"));
        let narrow = fit(&items, 6.0, 120.0, false);
        let kinds: Vec<_> = narrow.iter().map(|(i, _)| i.kind).collect();
        assert_eq!(kinds, [ActionKind::Start, ActionKind::Timer]);
        assert!(fit(&items, 6.0, 0.0, true).is_empty());
    }

    struct Fake {
        sessions: Vec<MediaState>,
        sent: Vec<(String, MediaCommand)>,
    }
    impl MediaSessions for Fake {
        fn sessions(&mut self) -> Vec<MediaState> {
            self.sessions.clone()
        }
        fn command(&mut self, app_id: &str, command: MediaCommand) {
            self.sent.push((app_id.into(), command));
        }
    }

    #[test]
    fn playing_session_wins_and_commands_respect_capabilities() {
        let s = |id: &str, playing, current| MediaState {
            app_id: id.into(),
            playing,
            current,
            can_play_pause: true,
            ..MediaState::default()
        };
        let mut fake = Fake { sessions: vec![s("a", false, true), s("b", true, false)], sent: Vec::new() };
        assert_eq!(resolve_session(&fake.sessions).unwrap().app_id, "b");
        run_media_command(&mut fake, MediaCommand::PlayPause);
        run_media_command(&mut fake, MediaCommand::Next);
        assert_eq!(fake.sent, [("b".to_string(), MediaCommand::PlayPause)]);
        fake.sessions[1].playing = false;
        assert_eq!(resolve_session(&fake.sessions).unwrap().app_id, "a");
        assert!(resolve_session(&[]).is_none());
    }

    #[test]
    fn player_window_matches_by_tier() {
        let groups = [("", r"C:\x\spotifyhelper.exe"), ("", r"C:\x\Spotify.exe"), ("Pkg!Spotify", r"C:\y\host.exe")];
        assert_eq!(match_player("Spotify.exe", &groups), Some(1));
        assert_eq!(match_player("pkg!spotify", &groups), Some(2));
        assert_eq!(match_player("chrome", &groups), None);
        assert_eq!(match_player("", &groups), None);
    }

    #[test]
    fn seeking_stays_inside_the_track_and_asks_the_player() {
        assert_eq!(seek_at(60.0, 10.0, 100.0, 200_000), 100_000);
        assert_eq!(seek_at(-5.0, 10.0, 100.0, 200_000), 0);
        assert_eq!(seek_at(500.0, 10.0, 100.0, 200_000), 200_000);
        assert_eq!(seek_at(50.0, 10.0, 0.0, 200_000), 0);
        assert_eq!((seek_step(2_000, 9_000, false), seek_step(8_000, 9_000, true)), (0, 9_000));
        assert_eq!((track_time(65_400), track_time(3_725_000)), ("1:05".into(), "1:02:05".into()));

        let mut fake =
            Fake { sessions: vec![MediaState { app_id: "a".into(), ..Default::default() }], sent: Vec::new() };
        run_media_command(&mut fake, MediaCommand::Seek(7));
        assert!(fake.sent.is_empty());
        fake.sessions[0].can_seek = true;
        run_media_command(&mut fake, MediaCommand::Seek(7));
        assert_eq!(fake.sent, [("a".to_string(), MediaCommand::Seek(7))]);
    }

    #[test]
    fn a_seek_drag_previews_and_seeks_once() {
        use SeekInput::{Move, Press, Release};
        use SeekStep::{Preview, Seek};
        let line = Some(SeekLine { left: 100.0, width: 200.0, duration_ms: 10_000 });
        let mut drag = None;
        let mut step = |input, under, x| seek_drag(&mut drag, input, under, x);
        assert_eq!(step(Move { down: false }, line, 150.0), None);
        assert_eq!(step(Press, None, 150.0), None);
        assert_eq!(step(Release, None, 150.0), None);

        assert_eq!(step(Press, line, 150.0), Some(Preview(2_500)));
        assert_eq!(step(Move { down: true }, None, 200.0), Some(Preview(5_000)));
        assert_eq!(step(Release, None, 250.0), Some(Seek(7_500)));
        assert_eq!(step(Release, None, 250.0), None);

        // Let go far off the line: it still ends, at the nearer end.
        assert_eq!(step(Press, line, 150.0), Some(Preview(2_500)));
        assert_eq!(step(Release, None, 900.0), Some(Seek(10_000)));

        // The release was lost.
        assert_eq!(step(Press, line, 150.0), Some(Preview(2_500)));
        assert_eq!(step(Move { down: false }, None, 120.0), Some(Seek(1_000)));
        assert_eq!(step(Move { down: false }, None, 200.0), None);
    }

    #[test]
    fn media_progress_extrapolates_and_ticks_only_when_playing_and_visible() {
        assert_eq!(media_progress(10_000, 0, true, 1_000), None);
        assert!((media_progress(10_000, 100_000, false, 5_000).unwrap() - 0.10).abs() < 1e-6);
        assert!((media_progress(10_000, 100_000, true, 5_000).unwrap() - 0.15).abs() < 1e-6);
        assert!((media_progress(95_000, 100_000, true, 10_000).unwrap() - 1.0).abs() < 1e-6);

        assert!((media_progress_stepped(10_000, 100_000, true, 999).unwrap() - 0.10).abs() < 1e-6);
        assert!((media_progress_stepped(10_000, 100_000, true, 1_000).unwrap() - 0.11).abs() < 1e-6);

        assert!(!should_tick_media(false, true, 100_000, 10_000, 0));
        assert!(!should_tick_media(true, false, 100_000, 10_000, 0));
        assert!(!should_tick_media(true, true, 0, 0, 0));
        assert!(!should_tick_media(true, true, 100_000, 90_000, 10_000));
        assert!(should_tick_media(true, true, 100_000, 10_000, 0));

        assert_eq!(next_media_wake(false, true, 100_000, 10_000, 0), None);
        assert_eq!(next_media_wake(true, false, 100_000, 10_000, 0), None);
        assert_eq!(next_media_wake(true, true, 100_000, 10_000, 0), Some(Duration::from_millis(1000)));
        assert_eq!(next_media_wake(true, true, 100_000, 10_000, 250), Some(Duration::from_millis(750)));
        assert_eq!(next_media_wake(true, true, 100_000, 10_000, 1000), Some(Duration::from_millis(1000)));
    }

    #[test]
    fn match_player_window_prefers_title_then_foreground_then_first() {
        use crate::apps::{AppGroup, Identity, Window};
        let chrome = Identity { exe_path: r"C:\Chrome\chrome.exe".into(), ..Default::default() };
        let groups = vec![
            AppGroup {
                identity: Identity { exe_path: r"C:\Apps\notes.exe".into(), ..Default::default() },
                windows: vec![Window { id: 1, title: "Notes".into(), ..Default::default() }],
                ..Default::default()
            },
            AppGroup {
                identity: chrome,
                windows: vec![
                    Window { id: 10, title: "Docs - Google Chrome".into(), ..Default::default() },
                    Window { id: 11, title: "Paper Lighthouse - YouTube - Google Chrome".into(), ..Default::default() },
                ],
                ..Default::default()
            },
        ];
        assert_eq!(match_player_window("chrome.exe", "Paper Lighthouse", &groups, 10), Some((1, 11)));
        assert_eq!(match_player_window("chrome.exe", "Other Song", &groups, 10), Some((1, 10)));
        assert_eq!(match_player_window("chrome.exe", "", &groups, 99), Some((1, 10)));
        assert_eq!(match_player_window("spotify.exe", "Paper Lighthouse", &groups, 10), None);
    }

    #[test]
    fn chip_shows_the_soonest_time() {
        let mut t = TimerState::new();
        assert_eq!(chip_text(&t, "pomodoro", 0), None);
        t.pomodoro_start(0, PomodoroSettings::default());
        assert_eq!(chip_text(&t, "pomodoro", 500).unwrap(), "25:00");
        t.create_timer(0, Duration::from_secs(90), "", false);
        assert_eq!(chip_text(&t, "timer", 0).unwrap(), "01:30");
        assert_eq!(chip_text(&t, "stopwatch", 0), None);
        t.stopwatch_action(0, "start");
        assert_eq!(chip_text(&t, "stopwatch", 3_700_500).unwrap(), "1:01:40");
    }

    #[test]
    fn wakes_every_second_only_while_shown() {
        let mut t = TimerState::new();
        assert_eq!(next_wake(&t, 0, true), None);
        t.create_timer(0, Duration::from_secs(90), "", false);
        assert_eq!(next_wake(&t, 250, false), Some(Duration::from_millis(89_750)));
        assert_eq!(next_wake(&t, 250, true), Some(Duration::from_millis(750)));
        assert_eq!(next_wake(&t, 1000, true), Some(Duration::from_millis(1000)));
        let mut paused = TimerState::new();
        paused.pomodoro_start(0, PomodoroSettings::default());
        paused.pomodoro_pause(10);
        assert_eq!(next_wake(&paused, 20, true), None);
        paused.stopwatch_action(0, "start");
        assert_eq!(next_wake(&paused, 1300, true), Some(Duration::from_millis(700)));
        assert_eq!(next_wake(&paused, 1300, false), None);
    }

    #[test]
    fn recorder_chip_text() {
        assert_eq!(RecorderChip::Idle.text(), None);
        assert_eq!(RecorderChip::Recording { secs: 65 }.text().unwrap(), "01:05");
        assert_eq!(RecorderChip::Transcribing { percent: percent(0.414) }.text().unwrap(), "41 %");
        assert_eq!(percent(f64::NAN), 0);
        assert_eq!(cycle_step(5, 4), 1);
    }
}
