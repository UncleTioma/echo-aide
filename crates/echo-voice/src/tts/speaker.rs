//! Speaks a reply sentence by sentence; can be cut at any moment and keeps quiet while recording.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use echo_core::i18n::tr;

use super::{speech_chunks, AudioSink, Clip, Synthesizer, TtsError, TtsEvent};
use crate::recorder::RecordingActivity;

type EventFn = Box<dyn Fn(TtsEvent) + Send>;

enum Msg {
    Clip(Result<Clip, TtsError>),
    SynthDone,
    Played(bool),
    Cancel,
}

struct Utterance {
    chunks: Vec<String>,
    cancel: Arc<AtomicBool>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

#[derive(Default)]
struct State {
    pending: Option<Utterance>,
    /// Cancel flag and inbox of the utterance being spoken.
    current: Option<(Arc<AtomicBool>, Sender<Msg>)>,
    quit: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    synth: Arc<dyn Synthesizer>,
    sink: Arc<dyn AudioSink>,
    activity: RecordingActivity,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Silences on the caller's thread: does not wait for the worker.
    fn cancel_all(&self, st: &mut State) {
        st.pending = None;
        let Some((cancel, tx)) = &st.current else { return };
        cancel.store(true, Ordering::SeqCst);
        self.sink.stop();
        self.synth.abort();
        let _ = tx.send(Msg::Cancel);
    }
}

pub struct Speaker {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Speaker {
    /// The worker thread sleeps until there is something to say. `on_event` runs on it.
    pub fn new(
        synth: Arc<dyn Synthesizer>,
        sink: Arc<dyn AudioSink>,
        activity: RecordingActivity,
        on_event: impl Fn(TtsEvent) + Send + 'static,
    ) -> Result<Self, TtsError> {
        let shared = Arc::new(Shared { state: Mutex::default(), wake: Condvar::new(), synth, sink, activity });
        let weak = Arc::downgrade(&shared);
        shared.activity.subscribe(move |active| {
            if let Some(shared) = weak.upgrade().filter(|_| active) {
                shared.cancel_all(&mut shared.lock());
            }
        });
        let s = Arc::clone(&shared);
        let on_event: EventFn = Box::new(on_event);
        let worker = std::thread::Builder::new()
            .name("echo-tts".into())
            .spawn(move || worker_loop(&s, &on_event))
            .map_err(|e| TtsError::Playback(e.to_string()))?;
        Ok(Self { shared, worker: Some(worker) })
    }

    /// Replaces whatever is being said. Refused while the dictaphone is recording.
    pub fn speak(&self, text: &str) -> Result<(), TtsError> {
        if self.shared.activity.is_active() {
            return Err(TtsError::Recording);
        }
        let chunks = speech_chunks(text);
        let mut st = self.shared.lock();
        self.shared.cancel_all(&mut st);
        if !chunks.is_empty() {
            let (tx, rx) = mpsc::channel();
            st.pending = Some(Utterance { chunks, cancel: Arc::default(), tx, rx });
            self.shared.wake.notify_one();
        }
        Ok(())
    }

    pub fn stop(&self) {
        self.shared.cancel_all(&mut self.shared.lock());
    }

    pub fn is_speaking(&self) -> bool {
        let st = self.shared.lock();
        st.pending.is_some() || st.current.as_ref().is_some_and(|(c, _)| !c.load(Ordering::SeqCst))
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        {
            let mut st = self.shared.lock();
            st.quit = true;
            self.shared.cancel_all(&mut st);
            self.shared.wake.notify_one();
        }
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}

fn worker_loop(shared: &Arc<Shared>, on_event: &EventFn) {
    loop {
        let utterance = {
            let mut st = shared.lock();
            st.current = None;
            loop {
                if st.quit {
                    return;
                }
                if let Some(u) = st.pending.take() {
                    st.current = Some((Arc::clone(&u.cancel), u.tx.clone()));
                    break u;
                }
                st = shared.wake.wait(st).unwrap_or_else(|e| e.into_inner());
            }
        };
        on_event(TtsEvent::Started);
        let end = say(shared, utterance);
        // Cleared before the event so that `is_speaking` is already false in the handler.
        shared.lock().current = None;
        on_event(end);
    }
}

/// Plays the clips in order while the next ones are synthesized (two ahead at most).
fn say(shared: &Arc<Shared>, u: Utterance) -> TtsEvent {
    let Utterance { chunks, cancel, tx, rx } = u;
    let (permit, permits) = mpsc::channel();
    let _ = permit.send(());
    let _ = permit.send(());
    let synth = Arc::clone(&shared.synth);
    let (stop, out) = (Arc::clone(&cancel), tx.clone());
    // Not joined: after a cancel it ends by itself once `permit` or `rx` is gone.
    let spawned = std::thread::Builder::new().name("echo-tts-synth".into()).spawn(move || {
        for chunk in chunks {
            if permits.recv().is_err() || stop.load(Ordering::SeqCst) {
                return;
            }
            let clip = synth.synthesize(&chunk, &stop);
            let failed = clip.is_err();
            if out.send(Msg::Clip(clip)).is_err() || failed {
                return;
            }
        }
        let _ = out.send(Msg::SynthDone);
    });
    if let Err(e) = spawned {
        return TtsEvent::Failed(e.to_string());
    }

    let mut ready = VecDeque::new();
    let (mut playing, mut synth_done) = (false, false);
    loop {
        let Ok(msg) = rx.recv() else { return TtsEvent::Stopped };
        match msg {
            Msg::Cancel => return TtsEvent::Stopped,
            Msg::Clip(Ok(clip)) => ready.push_back(clip),
            Msg::Clip(Err(e)) => {
                if cancel.load(Ordering::SeqCst) {
                    return TtsEvent::Stopped;
                }
                shared.sink.stop();
                return TtsEvent::Failed(e.to_string());
            }
            Msg::SynthDone => synth_done = true,
            Msg::Played(to_end) => {
                playing = false;
                if !to_end && !cancel.load(Ordering::SeqCst) {
                    let why = tr("the output device is unavailable").to_string();
                    return TtsEvent::Failed(TtsError::Playback(why).to_string());
                }
            }
        }
        if cancel.load(Ordering::SeqCst) {
            return TtsEvent::Stopped;
        }
        if playing {
            continue;
        }
        if let Some(clip) = ready.pop_front() {
            // Under the lock `stop` cannot fall between the check and the start of the sound.
            let _st = shared.lock();
            if cancel.load(Ordering::SeqCst) || shared.activity.is_active() {
                return TtsEvent::Stopped;
            }
            let tx = tx.clone();
            // `done` only sends: the sink may call it from inside `stop`, under our lock.
            shared.sink.play(clip, Box::new(move |to_end| drop(tx.send(Msg::Played(to_end)))));
            playing = true;
            let _ = permit.send(());
        } else if synth_done {
            return TtsEvent::Finished;
        }
    }
}
