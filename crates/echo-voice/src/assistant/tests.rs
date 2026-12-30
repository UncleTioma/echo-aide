//! Whole turns with a fake microphone, recognition, voice and sound card.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Instant;

use echo_core::voice::{LISTEN_TIMEOUT, THINK_TIMEOUT};

use super::*;
use crate::capture::CHUNK;
use crate::recorder::RecordingActivity;
use crate::stt::MockStt;
use crate::tts::{AudioSink, Clip, DoneFn, Synthesizer};

type Sink = Arc<Mutex<Option<CaptureSink>>>;

/// Counts open microphones.
struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Synth;

impl Synthesizer for Synth {
    fn synthesize(&self, _sentence: &str, _cancel: &std::sync::atomic::AtomicBool) -> Result<Clip, TtsError> {
        Ok(Clip { samples: vec![0; 8], rate: 16_000, channels: 1 })
    }
    fn abort(&self) {}
}

/// Holds the clip until the test or `stop` ends it.
#[derive(Default)]
struct Card {
    playing: Mutex<Option<DoneFn>>,
    stops: AtomicUsize,
}

impl Card {
    fn end(&self, to_end: bool) -> bool {
        let done = self.playing.lock().unwrap().take();
        done.map(|d| d(to_end)).is_some()
    }
}

impl AudioSink for Card {
    fn play(&self, _clip: Clip, done: DoneFn) {
        *self.playing.lock().unwrap() = Some(done);
    }
    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
        self.end(false);
    }
}

struct Fake {
    sink: Sink,
    open: Arc<AtomicUsize>,
    stt: MockStt,
    installed: bool,
    card: Arc<Card>,
    activity: RecordingActivity,
    cues: Arc<AtomicUsize>,
}

impl VoiceIo for Fake {
    fn cue(&mut self) {
        self.cues.fetch_add(1, Ordering::SeqCst);
    }

    fn open_mic(&mut self, sink: CaptureSink) -> Result<Box<dyn Any>, String> {
        *self.sink.lock().unwrap() = Some(sink);
        self.open.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Open(self.open.clone())))
    }

    fn engine(&mut self) -> Result<EngineFactory, String> {
        if !self.installed {
            return Err("not installed".into());
        }
        let stt = self.stt.clone();
        Ok(Box::new(move || Ok(Box::new(stt) as Box<dyn SttEngine>)))
    }

    fn speaker(&mut self, events: SpeechEvents) -> Result<Speaker, TtsError> {
        Speaker::new(Arc::new(Synth), self.card.clone(), self.activity.clone(), events)
    }
}

struct Rig {
    driver: VoiceDriver<Fake>,
    sink: Sink,
    open: Arc<AtomicUsize>,
    card: Arc<Card>,
    activity: RecordingActivity,
    woken: Receiver<()>,
    cues: Arc<AtomicUsize>,
}

fn rig(stt: MockStt, installed: bool) -> Rig {
    let (sink, open, card) = (Sink::default(), Arc::<AtomicUsize>::default(), Arc::<Card>::default());
    let activity = RecordingActivity::default();
    let cues = Arc::<AtomicUsize>::default();
    let io =
        Fake {
            sink: sink.clone(),
            open: open.clone(),
            stt,
            installed,
            card: card.clone(),
            activity: activity.clone(),
            cues: cues.clone(),
        };
    let (tx, woken) = mpsc::channel();
    let tx = Mutex::new(tx);
    let driver = VoiceDriver::new(
        io,
        Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        }),
    );
    Rig { driver, sink, open, card, activity, woken, cues }
}

fn text(t: &str) -> MockStt {
    MockStt { result: t.into(), err: None }
}

const T: Duration = Duration::from_secs(1);

impl Rig {
    fn say(&self, loud: bool, chunks: usize) {
        let mut guard = self.sink.lock().unwrap();
        let sink = guard.as_mut().expect("no microphone");
        for i in 0..chunks {
            let amp: i16 = if loud { 8_000 } else { 0 };
            let pcm = (0..CHUNK).map(|n| if n % 2 == 0 { amp } else { -amp }).collect();
            sink(CaptureEvent::Chunk { start: (i * CHUNK) as u64, pcm });
        }
    }

    /// Speech followed by enough silence for the VAD to stop.
    fn utterance(&self) {
        self.say(true, 20);
        self.say(false, 45);
    }

    fn until(&mut self, what: &str, ok: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            self.driver.poll(T);
            if ok(self) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}: {:?}", self.driver.view());
            let _ = self.woken.recv_timeout(Duration::from_millis(5));
        }
    }

    /// Up to the question for the brain.
    fn ask(&mut self) -> (u64, String) {
        self.driver.toggle(T);
        assert_eq!(self.driver.take_requests(), [Request::Dismiss]);
        self.utterance();
        self.until("the transcript", |r| r.driver.phase() == Phase::Thinking);
        match self.driver.take_requests().pop() {
            Some(Request::Ask { turn, text }) => (turn, text),
            other => panic!("no question: {other:?}"),
        }
    }

    fn speaking(&mut self) {
        let (turn, _) = self.ask();
        self.driver.reply(turn, Some("It is sunny.".into()), T);
        self.until("the sound", |r| r.card.playing.lock().unwrap().is_some());
        assert_eq!(self.driver.phase(), Phase::Speaking);
    }
}

#[test]
fn a_turn_from_hotkey_to_spoken_reply() {
    let mut r = rig(text("яка погода"), true);
    r.driver.toggle(T);
    assert_eq!(r.driver.phase(), Phase::Listening);
    r.say(true, 6);
    r.driver.poll(T);
    assert!(r.driver.view().unwrap().level > 0.5);
    r.driver.cancel(T);
    r.driver.take_requests();

    let (turn, question) = r.ask();
    assert_eq!(question, "яка погода");
    assert_eq!(r.open.load(Ordering::SeqCst), 0, "the microphone is closed while thinking");
    r.driver.reply(turn, Some("Sunny.".into()), T);
    r.until("the sound", |r| r.card.playing.lock().unwrap().is_some());
    assert!(r.card.end(true));
    r.until("the end", |r| r.driver.phase() == Phase::Idle);
    assert_eq!(r.driver.deadline(), None);
}

#[test]
fn silence_asks_nothing() {
    let mut r = rig(text("x"), true);
    r.driver.toggle(T);
    r.say(false, 140);
    r.until("idle", |r| r.driver.phase() == Phase::Idle);
    assert_eq!(r.open.load(Ordering::SeqCst), 0);
    assert_eq!(r.driver.take_requests(), [Request::Dismiss]);
}

#[test]
fn the_cue_ends_a_request_but_not_a_cancel() {
    let mut r = rig(text("hello"), true);
    r.driver.toggle(T);
    r.driver.cancel(T);
    r.driver.take_requests();
    assert_eq!(r.cues.load(Ordering::SeqCst), 0);
    r.ask();
    assert_eq!(r.cues.load(Ordering::SeqCst), 1);
    let mut r = rig(text("x"), true);
    r.driver.toggle(T);
    r.say(false, 140);
    r.until("idle", |r| r.driver.phase() == Phase::Idle);
    assert_eq!(r.cues.load(Ordering::SeqCst), 1, "silence ends with the cue too");
}

#[test]
fn the_start_of_the_recording_that_holds_the_cue_is_dropped() {
    let heard = Arc::new(AtomicUsize::new(0));
    let count = heard.clone();
    let sink: CaptureSink = Box::new(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let mut sink = super::mic::after_cue(sink, super::mic::CUE_SKIP);
    for i in 0..8 {
        sink(CaptureEvent::Chunk { start: i, pcm: vec![0; 480] });
    }
    sink(CaptureEvent::Reconnected);
    // 2400 samples are five chunks of 480.
    assert_eq!(heard.load(Ordering::SeqCst), 3 + 1);
    assert_eq!(crate::playback::CUE_WAV.len(), 2604);
}

#[test]
fn a_new_press_cuts_the_voice_and_listens() {
    let mut r = rig(text("hello"), true);
    r.speaking();
    r.driver.toggle(T);
    assert!(r.card.stops.load(Ordering::SeqCst) > 0);
    assert_eq!(r.driver.phase(), Phase::Listening);
    assert_eq!(r.open.load(Ordering::SeqCst), 1);
    // The end of the cut speech arrives late and changes nothing.
    r.driver.poll(T);
    assert_eq!(r.driver.phase(), Phase::Listening);
}

#[test]
fn escape_cuts_the_voice() {
    let mut r = rig(text("hello"), true);
    r.speaking();
    r.driver.cancel(T);
    assert!(r.card.stops.load(Ordering::SeqCst) > 0);
    assert_eq!(r.driver.phase(), Phase::Idle);
    assert_eq!(r.driver.take_requests(), [Request::Dismiss]);
}

#[test]
fn nothing_is_spoken_while_recording() {
    let mut r = rig(text("hello"), true);
    let _recording = r.activity.begin();
    let (turn, _) = r.ask();
    r.driver.reply(turn, Some("Sunny.".into()), T);
    assert_eq!(r.driver.phase(), Phase::Idle);
    assert!(r.card.playing.lock().unwrap().is_none());
    assert!(matches!(r.driver.take_requests().as_slice(), [Request::Warn(_)]));
}

#[test]
fn failures_end_on_the_pill() {
    let mut r = rig(text("x"), false);
    r.driver.toggle(T);
    assert_eq!(r.driver.phase(), Phase::Failed);
    assert_eq!(r.driver.view().unwrap().text, "not installed");
    assert_eq!(r.open.load(Ordering::SeqCst), 0, "no capture without recognition");

    let broken = MockStt { result: String::new(), err: Some(crate::stt::SttError::Timeout) };
    let mut r = rig(broken, true);
    r.driver.toggle(T);
    r.utterance();
    r.until("the error", |r| r.driver.phase() == Phase::Failed);

    let mut r = rig(text("x"), true);
    r.driver.toggle(T);
    (r.sink.lock().unwrap().as_mut().unwrap())(CaptureEvent::Failed("no device".into()));
    r.driver.poll(T);
    assert_eq!(r.driver.view().unwrap().text, "no device");
    assert_eq!(r.open.load(Ordering::SeqCst), 0);
}

#[test]
fn timeouts_release_the_microphone_and_the_question() {
    let mut r = rig(text("x"), true);
    r.driver.toggle(T);
    r.driver.poll(T + LISTEN_TIMEOUT);
    assert_eq!(r.driver.phase(), Phase::Failed);
    assert_eq!(r.open.load(Ordering::SeqCst), 0);

    let mut r = rig(text("x"), true);
    r.ask();
    r.driver.poll(T + THINK_TIMEOUT);
    assert_eq!(r.driver.phase(), Phase::Failed);
    assert_eq!(r.driver.take_requests(), [Request::Dismiss]);
}
