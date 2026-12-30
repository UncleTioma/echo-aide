//! Voice mode around [`echo_core::voice::Session`]: opens the microphone, runs speech
//! recognition on a worker thread and speaks the reply. The brain stays with the caller: the
//! driver hands out [`Request`]s and gets [`VoiceDriver::reply`] back.
//!
//! Everything device-bound is behind [`VoiceIo`], so tests run without a microphone, models or
//! a sound card.

mod listener;
#[cfg(windows)]
pub mod mic;

#[cfg(test)]
mod tests;

use std::any::Any;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use echo_core::voice::{Command, Input, Phase, Session, View};

pub use listener::{Heard, Listener};

use crate::capture::CaptureEvent;
use crate::stt::{CancelToken, SttEngine};
use crate::tts::{Speaker, TtsError, TtsEvent};

pub type CaptureSink = Box<dyn FnMut(CaptureEvent) + Send>;
/// Builds the recognition engine; runs on the worker thread (loading it may take a moment).
pub type EngineFactory = Box<dyn FnOnce() -> Result<Box<dyn SttEngine>, String> + Send>;
pub type SpeechEvents = Box<dyn Fn(TtsEvent) + Send>;
pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub trait VoiceIo {
    /// Capture until the returned handle is dropped.
    fn open_mic(&mut self, sink: CaptureSink) -> Result<Box<dyn Any>, String>;
    /// `Err` (a message for the user) when recognition is not installed.
    fn engine(&mut self) -> Result<EngineFactory, String>;
    fn speaker(&mut self, events: SpeechEvents) -> Result<Speaker, TtsError>;
    /// The sound of a finished request.
    fn cue(&mut self) {}
}

/// What the caller has to do for the driver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Ask {
        turn: u64,
        text: String,
    },
    /// Cancel a running question and hide the previous answer.
    Dismiss,
    /// Something for the log.
    Warn(String),
}

struct Waker {
    tx: Sender<Input>,
    wake: Wake,
}

impl Waker {
    fn send(tx: &Sender<Input>, wake: &Wake, input: Input) {
        if tx.send(input).is_ok() {
            wake();
        }
    }
}

pub struct VoiceDriver<I: VoiceIo> {
    io: I,
    session: Session,
    post: Waker,
    rx: Receiver<Input>,
    mic: Option<Box<dyn Any>>,
    engine: Option<EngineFactory>,
    /// Filled by the capture thread, taken by the recognition of the same turn.
    audio: Arc<Mutex<Vec<f32>>>,
    stt: Option<CancelToken>,
    speaker: Option<Speaker>,
    requests: Vec<Request>,
}

impl<I: VoiceIo> VoiceDriver<I> {
    /// `wake` is called from worker threads when [`VoiceDriver::poll`] has something to do.
    pub fn new(io: I, wake: Wake) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            io,
            session: Session::default(),
            post: Waker { tx, wake },
            rx,
            mic: None,
            engine: None,
            audio: Arc::default(),
            stt: None,
            speaker: None,
            requests: Vec::new(),
        }
    }

    pub fn phase(&self) -> Phase {
        self.session.phase()
    }

    pub fn view(&self) -> Option<View> {
        self.session.view()
    }

    pub fn deadline(&self) -> Option<Duration> {
        self.session.deadline()
    }

    pub fn toggle(&mut self, now: Duration) {
        self.handle(Input::Toggle, now);
    }

    pub fn cancel(&mut self, now: Duration) {
        self.handle(Input::Cancel, now);
    }

    /// The brain finished the question of `turn`; `speak` is what to say aloud.
    pub fn reply(&mut self, turn: u64, speak: Option<String>, now: Duration) {
        self.handle(Input::Replied { turn, speak }, now);
    }

    /// Applies what the worker threads reported and any timeout that passed.
    pub fn poll(&mut self, now: Duration) {
        while let Ok(input) = self.rx.try_recv() {
            self.handle(input, now);
        }
        self.handle(Input::Tick, now);
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    fn handle(&mut self, input: Input, now: Duration) {
        // Only a request that ran its course ends with the cue, not a cancel or a failure.
        let captured = matches!(input, Input::Captured { .. });
        for command in self.session.handle(input, now) {
            if captured && command == Command::StopCapture {
                self.io.cue();
            }
            self.run(command, now);
        }
        // Devices and threads are not kept past the phase that needs them.
        if self.session.phase() != Phase::Speaking {
            self.speaker = None;
        }
    }

    fn run(&mut self, command: Command, now: Duration) {
        match command {
            Command::StartCapture { turn } => {
                if let Err(message) = self.start_capture(turn) {
                    self.handle(Input::CaptureFailed { turn, message }, now);
                }
            }
            Command::StopCapture => {
                self.mic = None;
                if self.session.phase() != Phase::Transcribing {
                    self.engine = None;
                }
            }
            Command::Transcribe { turn } => self.transcribe(turn, now),
            Command::CancelTranscribe => {
                if let Some(cancel) = self.stt.take() {
                    cancel.cancel();
                }
            }
            Command::Ask { turn, text } => self.requests.push(Request::Ask { turn, text }),
            Command::Speak { turn, text } => {
                if let Err(e) = self.speak(turn, &text) {
                    self.requests.push(Request::Warn(format!("voice reply: {e}")));
                    self.handle(Input::SpeechEnded { turn }, now);
                }
            }
            Command::StopSpeech => self.speaker = None,
            Command::Dismiss => self.requests.push(Request::Dismiss),
        }
    }

    fn start_capture(&mut self, turn: u64) -> Result<(), String> {
        // Without a recognition engine there is nothing to record for.
        self.engine = Some(self.io.engine()?);
        // A fresh buffer: a capture thread of an older turn may still hold the old one.
        self.audio = Arc::default();
        let (audio, tx, wake) = (self.audio.clone(), self.post.tx.clone(), self.post.wake.clone());
        let mut listener = Listener::new(Default::default());
        let sink: CaptureSink = Box::new(move |event| {
            let input = match listener.push(event) {
                Some(Heard::Level(level)) => Input::Level { turn, level },
                Some(Heard::Done { samples, has_speech }) => {
                    *audio.lock().unwrap_or_else(|e| e.into_inner()) = samples;
                    Input::Captured { turn, has_speech }
                }
                Some(Heard::Failed(message)) => Input::CaptureFailed { turn, message },
                None => return,
            };
            Waker::send(&tx, &wake, input);
        });
        self.mic = Some(self.io.open_mic(sink)?);
        Ok(())
    }

    fn transcribe(&mut self, turn: u64, now: Duration) {
        let samples = std::mem::take(&mut *self.audio.lock().unwrap_or_else(|e| e.into_inner()));
        let Some(engine) = self.engine.take() else { return };
        let cancel = CancelToken::new();
        self.stt = Some(cancel.clone());
        let (tx, wake) = (self.post.tx.clone(), self.post.wake.clone());
        let spawned = std::thread::Builder::new().name("echo-voice-stt".into()).spawn(move || {
            let result = engine().and_then(|e| e.transcribe(&samples, &cancel).map_err(|e| e.to_string()));
            Waker::send(&tx, &wake, Input::Transcribed { turn, result });
        });
        if let Err(e) = spawned {
            self.handle(Input::Transcribed { turn, result: Err(e.to_string()) }, now);
        }
    }

    fn speak(&mut self, turn: u64, text: &str) -> Result<(), TtsError> {
        let (tx, wake) = (self.post.tx.clone(), self.post.wake.clone());
        let speaker = self.io.speaker(Box::new(move |event| {
            if event != TtsEvent::Started {
                Waker::send(&tx, &wake, Input::SpeechEnded { turn });
            }
        }))?;
        speaker.speak(text)?;
        self.speaker = Some(speaker);
        Ok(())
    }
}
