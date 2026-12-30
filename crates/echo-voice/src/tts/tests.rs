//! Speaker against a fake sidecar and a fake sink with a 10 ms render loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{AudioSink, Clip, DoneFn, Speaker, Synthesizer, TtsError, TtsEvent};
use crate::recorder::RecordingActivity;

const LIMIT: Duration = Duration::from_millis(100);
const BUFFER: Duration = Duration::from_millis(10);

#[derive(Default)]
struct FakeSynth {
    /// Hangs until aborted, like a piper that is still loading its model.
    hang: bool,
    fail: bool,
    said: Mutex<Vec<String>>,
    aborted: AtomicBool,
}

impl Synthesizer for FakeSynth {
    fn synthesize(&self, sentence: &str, cancel: &AtomicBool) -> Result<Clip, TtsError> {
        self.said.lock().unwrap().push(sentence.to_string());
        while self.hang && !cancel.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        if self.fail {
            return Err(TtsError::Synthesis("boom".into()));
        }
        // One sample is one millisecond.
        Ok(Clip { samples: vec![0; 40], rate: 1000, channels: 1 })
    }

    fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct FakeSink {
    /// Clips are this long regardless of their samples; zero means use the samples.
    length: Duration,
    stop: Mutex<Option<Sender<()>>>,
    played: Arc<Mutex<usize>>,
    silenced_at: Arc<Mutex<Option<Instant>>>,
}

impl AudioSink for FakeSink {
    fn play(&self, clip: Clip, done: DoneFn) {
        let (tx, rx) = mpsc::channel();
        *self.stop.lock().unwrap() = Some(tx);
        let length = if self.length.is_zero() { Duration::from_millis(clip.samples.len() as u64) } else { self.length };
        let (played, silenced) = (Arc::clone(&self.played), Arc::clone(&self.silenced_at));
        std::thread::spawn(move || {
            let end = Instant::now() + length;
            *played.lock().unwrap() += 1;
            while Instant::now() < end {
                std::thread::sleep(BUFFER);
                if rx.try_recv().is_ok() {
                    *silenced.lock().unwrap() = Some(Instant::now());
                    return done(false);
                }
            }
            done(true);
        });
    }

    fn stop(&self) {
        if let Some(tx) = self.stop.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }
}

struct Rig {
    speaker: Speaker,
    synth: Arc<FakeSynth>,
    sink: Arc<FakeSink>,
    activity: RecordingActivity,
    events: Receiver<TtsEvent>,
}

fn rig(synth: FakeSynth, sink: FakeSink) -> Rig {
    let (synth, sink) = (Arc::new(synth), Arc::new(sink));
    let activity = RecordingActivity::default();
    let (tx, events) = mpsc::channel();
    let speaker = Speaker::new(synth.clone(), sink.clone(), activity.clone(), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    Rig { speaker, synth, sink, activity, events }
}

impl Rig {
    fn event(&self) -> TtsEvent {
        self.events.recv_timeout(Duration::from_secs(5)).expect("event")
    }

    fn wait_playing(&self) {
        let end = Instant::now() + Duration::from_secs(5);
        while *self.sink.played.lock().unwrap() == 0 {
            assert!(Instant::now() < end, "nothing was played");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn silence_after(&self, start: Instant) -> Duration {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(t) = *self.sink.silenced_at.lock().unwrap() {
                return t - start;
            }
            assert!(Instant::now() < end, "the sink was never silenced");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn long_sink() -> FakeSink {
    FakeSink { length: Duration::from_secs(10), ..FakeSink::default() }
}

#[test]
fn speaks_every_sentence_in_order() {
    let r = rig(FakeSynth::default(), FakeSink::default());
    r.speaker.speak("One. Two. Three. Four.").unwrap();
    assert_eq!(r.event(), TtsEvent::Started);
    assert_eq!(r.event(), TtsEvent::Finished);
    assert_eq!(*r.synth.said.lock().unwrap(), ["One.", "Two.", "Three.", "Four."]);
    assert_eq!(*r.sink.played.lock().unwrap(), 4);
    assert!(!r.speaker.is_speaking());
}

#[test]
fn stop_silences_the_sink_within_100ms() {
    let r = rig(FakeSynth::default(), long_sink());
    r.speaker.speak("One. Two. Three. Four.").unwrap();
    r.wait_playing();
    let t = Instant::now();
    r.speaker.stop();
    let silent = r.silence_after(t);
    assert_eq!(r.event(), TtsEvent::Started);
    assert_eq!(r.event(), TtsEvent::Stopped);
    println!("sink silent after {silent:?}, speaker idle after {:?}", t.elapsed());
    assert!(silent <= LIMIT && t.elapsed() <= LIMIT);
    assert!(!r.speaker.is_speaking());
    assert_eq!(*r.sink.played.lock().unwrap(), 1, "nothing after the stop");
    // Two ahead plus one more once the first clip was taken to play.
    assert!(r.synth.said.lock().unwrap().len() <= 3);
}

#[test]
fn stop_during_synthesis_aborts_within_100ms() {
    let r = rig(FakeSynth { hang: true, ..FakeSynth::default() }, FakeSink::default());
    r.speaker.speak("One.").unwrap();
    assert_eq!(r.event(), TtsEvent::Started);
    let t = Instant::now();
    r.speaker.stop();
    assert_eq!(r.event(), TtsEvent::Stopped);
    assert!(t.elapsed() <= LIMIT, "{:?}", t.elapsed());
    assert!(r.synth.aborted.load(Ordering::SeqCst));
    assert_eq!(*r.sink.played.lock().unwrap(), 0);
}

#[test]
fn a_new_text_replaces_the_old_one() {
    let r = rig(FakeSynth::default(), long_sink());
    r.speaker.speak("Old.").unwrap();
    r.wait_playing();
    r.speaker.speak("New.").unwrap();
    assert_eq!(r.event(), TtsEvent::Started);
    assert_eq!(r.event(), TtsEvent::Stopped);
    assert_eq!(r.event(), TtsEvent::Started);
    assert!(r.speaker.is_speaking());
}

#[test]
fn synthesis_errors_are_reported() {
    let r = rig(FakeSynth { fail: true, ..FakeSynth::default() }, FakeSink::default());
    r.speaker.speak("One.").unwrap();
    assert_eq!(r.event(), TtsEvent::Started);
    assert!(matches!(r.event(), TtsEvent::Failed(e) if e.contains("boom")));
}

#[test]
fn a_recording_cuts_speech_and_mutes_until_it_ends() {
    let r = rig(FakeSynth::default(), long_sink());
    r.speaker.speak("One. Two.").unwrap();
    r.wait_playing();
    let t = Instant::now();
    let recording = r.activity.begin();
    assert!(r.silence_after(t) <= LIMIT);
    assert_eq!(r.event(), TtsEvent::Started);
    assert_eq!(r.event(), TtsEvent::Stopped);
    assert_eq!(r.speaker.speak("Three."), Err(TtsError::Recording));
    assert_eq!(*r.sink.played.lock().unwrap(), 1);
    drop(recording);
    r.speaker.speak("Four.").unwrap();
    assert_eq!(r.event(), TtsEvent::Started);
}
