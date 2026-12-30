//! System media sessions (GSMTC). A worker thread sleeps until Windows raises an event or
//! the UI sends a command; nothing is polled.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use echo_core::bar_actions::{resolve_session, run_media_command, MediaCommand, MediaSessions, MediaState};
use windows::core::{Result, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

/// Covers larger than this are ignored.
const MAX_COVER_BYTES: u64 = 4 * 1024 * 1024;

/// What the bar shows: the chosen session and its encoded cover picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub state: MediaState,
    pub cover: Vec<u8>,
}

enum Request {
    Changed,
    Command(MediaCommand),
    Quit,
}

pub struct MediaWorker {
    tx: Sender<Request>,
    pub rx: Receiver<Option<NowPlaying>>,
    join: Option<JoinHandle<()>>,
}

impl MediaWorker {
    /// `wake` runs on the worker after a new value was queued.
    pub fn start(wake: impl Fn() + Send + 'static) -> std::io::Result<MediaWorker> {
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let events = tx.clone();
        let join = std::thread::Builder::new().name("echo-media".into()).spawn(move || {
            // SAFETY: first apartment of this thread, left when the thread ends.
            let apartment = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            if let Err(e) = run(&requests, &events, &results, &wake) {
                crate::warn!("media sessions: {e}");
            }
            if apartment.is_ok() {
                // SAFETY: matches the successful initialisation above.
                unsafe { RoUninitialize() };
            }
        })?;
        Ok(MediaWorker { tx, rx, join: Some(join) })
    }

    pub fn command(&self, command: MediaCommand) {
        let _ = self.tx.send(Request::Command(command));
    }
}

impl Drop for MediaWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Request::Quit);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// The sessions of one moment and the event subscriptions on them.
struct Gsmtc {
    manager: Manager,
    events: Sender<Request>,
    watched: Vec<(Session, [i64; 3])>,
}

impl Gsmtc {
    fn resubscribe(&mut self) -> Result<()> {
        self.unsubscribe();
        for session in self.manager.GetSessions()? {
            let (a, b, c) = (self.events.clone(), self.events.clone(), self.events.clone());
            let media = session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = a.send(Request::Changed);
                Ok(())
            }))?;
            let playback = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = b.send(Request::Changed);
                Ok(())
            }))?;
            let timeline = session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = c.send(Request::Changed);
                Ok(())
            }))?;
            self.watched.push((session, [media, playback, timeline]));
        }
        Ok(())
    }

    fn unsubscribe(&mut self) {
        for (session, [media, playback, timeline]) in self.watched.drain(..) {
            let _ = session.RemoveMediaPropertiesChanged(media);
            let _ = session.RemovePlaybackInfoChanged(playback);
            let _ = session.RemoveTimelinePropertiesChanged(timeline);
        }
    }

    fn find(&self, app_id: &str) -> Option<&Session> {
        self.watched.iter().map(|w| &w.0).find(|s| s.SourceAppUserModelId().is_ok_and(|id| id == *app_id))
    }

    fn cover(&self, app_id: &str) -> Result<Vec<u8>> {
        let Some(session) = self.find(app_id) else {
            return Ok(Vec::new());
        };
        let stream = session.TryGetMediaPropertiesAsync()?.join()?.Thumbnail()?.OpenReadAsync()?.join()?;
        let size = stream.Size()?;
        if size == 0 || size > MAX_COVER_BYTES {
            return Ok(Vec::new());
        }
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        let read = reader.LoadAsync(size as u32)?.join()?;
        let mut bytes = vec![0; read as usize];
        reader.ReadBytes(&mut bytes)?;
        Ok(bytes)
    }
}

/// Where the track is: `(position_ms, duration_ms, permille rounded to percents)`.
fn timeline(session: &Session) -> Result<Option<(u64, u64, u16)>> {
    let t = session.GetTimelineProperties()?;
    let (start, end) = (t.StartTime()?.Duration, t.EndTime()?.Duration);
    if end <= start {
        return Ok(None);
    }
    let span = end - start;
    let at = (t.Position()?.Duration - start).clamp(0, span);
    let duration_ms = (span / 10_000) as u64;
    let position_ms = (at / 10_000) as u64;
    let progress = ((at * 100 / span) * 10) as u16;
    Ok(Some((position_ms, duration_ms, progress)))
}

fn read(session: &Session, current: &HSTRING) -> Result<MediaState> {
    let app = session.SourceAppUserModelId()?;
    let info = session.GetPlaybackInfo()?;
    let controls = info.Controls()?;
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let tl = timeline(session).ok().flatten();
    Ok(MediaState {
        title: props.Title()?.to_string_lossy(),
        artist: props.Artist()?.to_string_lossy(),
        current: app == *current,
        app_id: app.to_string_lossy(),
        playing: info.PlaybackStatus()? == Status::Playing,
        can_play_pause: controls.IsPlayPauseToggleEnabled()?,
        can_prev: controls.IsPreviousEnabled()?,
        can_next: controls.IsNextEnabled()?,
        progress: tl.map(|(_, _, p)| p),
        position_ms: tl.map(|(pos, _, _)| pos),
        duration_ms: tl.map(|(_, dur, _)| dur),
        can_seek: tl.is_some() && controls.IsPlaybackPositionEnabled().unwrap_or(false),
    })
}

impl MediaSessions for Gsmtc {
    fn sessions(&mut self) -> Vec<MediaState> {
        let current = self.manager.GetCurrentSession().and_then(|s| s.SourceAppUserModelId()).unwrap_or_default();
        self.watched.iter().filter_map(|(s, _)| read(s, &current).ok()).collect()
    }

    fn command(&mut self, app_id: &str, command: MediaCommand) {
        let Some(s) = self.find(app_id) else { return };
        if crate::quiet::quiet() {
            crate::quiet::blocked("media", app_id, &format!("{command:?}"));
            return;
        }
        let sent = match command {
            MediaCommand::PlayPause => s.TryTogglePlayPauseAsync(),
            MediaCommand::Next => s.TrySkipNextAsync(),
            MediaCommand::Previous => s.TrySkipPreviousAsync(),
            MediaCommand::Seek(ms) => s.GetTimelineProperties().and_then(|t| {
                // The player counts in 100 ns steps from the timeline's own start.
                s.TryChangePlaybackPositionAsync(t.StartTime()?.Duration + ms as i64 * 10_000)
            }),
        };
        if let Err(e) = sent.and_then(|op| op.join()) {
            crate::warn!("media command: {e}");
        }
    }
}

fn run(
    requests: &Receiver<Request>,
    events: &Sender<Request>,
    results: &Sender<Option<NowPlaying>>,
    wake: &dyn Fn(),
) -> Result<()> {
    let manager = Manager::RequestAsync()?.join()?;
    let changed = events.clone();
    let token = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = changed.send(Request::Changed);
        Ok(())
    }))?;
    let changed = events.clone();
    let current_token = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = changed.send(Request::Changed);
        Ok(())
    }))?;
    let mut port = Gsmtc { manager, events: events.clone(), watched: Vec::new() };
    let mut sent: Option<NowPlaying> = None;
    let mut request = Request::Changed;
    loop {
        match request {
            Request::Quit => break,
            Request::Command(command) => run_media_command(&mut port, command),
            Request::Changed => {
                if let Err(e) = port.resubscribe() {
                    crate::warn!("media sessions: {e}");
                }
                let sessions = port.sessions();
                // The cover is read every time: players often publish it after the title.
                let next = resolve_session(&sessions).map(|state| {
                    let cover = port.cover(&state.app_id).unwrap_or_default();
                    NowPlaying { state: state.clone(), cover }
                });
                if next != sent {
                    sent = next.clone();
                    if results.send(next).is_err() {
                        break;
                    }
                    wake();
                }
            }
        }
        let Ok(next) = requests.recv() else { break };
        request = next;
    }
    port.unsubscribe();
    let _ = port.manager.RemoveSessionsChanged(token);
    let _ = port.manager.RemoveCurrentSessionChanged(current_token);
    Ok(())
}
