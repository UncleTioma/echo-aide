//! Two-channel recorder core: "Me" (microphone) and "Them" (loopback) into two mono WAV sinks.
//! Pure state machine on the shared timeline; the threads live in `session`.

use std::fmt;
use std::io;

use super::core::CHUNK;
use crate::wav::WavWriter;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    Me,
    Them,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderState {
    Recording,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateError {
    pub from: RecorderState,
    pub action: &'static str,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot {} while {:?}", self.action, self.from)
    }
}

impl std::error::Error for StateError {}

/// Where recorded samples go. `WavWriter` in production, a `Vec` in tests.
pub trait SampleSink {
    fn write_samples(&mut self, pcm: &[i16]) -> io::Result<()>;
    fn finish(&mut self) -> io::Result<()>;
}

impl SampleSink for WavWriter {
    fn write_samples(&mut self, pcm: &[i16]) -> io::Result<()> {
        self.write(pcm)
    }

    fn finish(&mut self) -> io::Result<()> {
        self.close()
    }
}

impl SampleSink for Vec<i16> {
    fn write_samples(&mut self, pcm: &[i16]) -> io::Result<()> {
        self.extend_from_slice(pcm);
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub me_samples: u64,
    pub them_samples: u64,
    /// Timeline samples skipped by pauses (per channel, equal on both).
    pub paused_samples: u64,
}

struct Track<S> {
    sink: S,
    /// Timeline position of the next expected chunk.
    next: u64,
    written: u64,
}

pub struct DualWriter<S: SampleSink> {
    me: Track<S>,
    them: Option<Track<S>>,
    state: RecorderState,
    /// Closed pause ranges [from, to) on the timeline, chunk aligned.
    gaps: Vec<(u64, u64)>,
    open_from: Option<u64>,
    error: Option<io::ErrorKind>,
}

fn align_up(pos: u64) -> u64 {
    pos.div_ceil(CHUNK as u64) * CHUNK as u64
}

impl<S: SampleSink> DualWriter<S> {
    pub fn new(me: S, them: Option<S>) -> Self {
        let track = |sink| Track { sink, next: 0, written: 0 };
        Self {
            me: track(me),
            them: them.map(track),
            state: RecorderState::Recording,
            gaps: Vec::new(),
            open_from: None,
            error: None,
        }
    }

    pub fn state(&self) -> RecorderState {
        self.state
    }

    /// First write error, if any; the recorder keeps going so the other channel survives.
    pub fn error(&self) -> Option<io::ErrorKind> {
        self.error
    }

    pub fn written(&self, ch: Channel) -> u64 {
        match ch {
            Channel::Me => self.me.written,
            Channel::Them => self.them.as_ref().map_or(0, |t| t.written),
        }
    }

    /// `at` is the current timeline position; chunks from there on are dropped until `resume`.
    pub fn pause(&mut self, at: u64) -> Result<(), StateError> {
        if self.state != RecorderState::Recording {
            return Err(StateError { from: self.state, action: "pause" });
        }
        self.state = RecorderState::Paused;
        self.open_from = Some(align_up(at));
        Ok(())
    }

    pub fn resume(&mut self, at: u64) -> Result<(), StateError> {
        if self.state != RecorderState::Paused {
            return Err(StateError { from: self.state, action: "resume" });
        }
        self.state = RecorderState::Recording;
        if let Some(from) = self.open_from.take() {
            let to = align_up(at).max(from);
            if to > from {
                self.gaps.push((from, to));
            }
        }
        Ok(())
    }

    fn is_skipped(&self, pos: u64) -> bool {
        self.open_from.is_some_and(|f| pos >= f) || self.gaps.iter().any(|&(f, t)| pos >= f && pos < t)
    }

    /// Feeds one chunk. Holes in the timeline (fast-forward) are filled with silence so the two
    /// files never drift apart.
    pub fn push(&mut self, ch: Channel, start: u64, pcm: &[i16]) {
        if self.state == RecorderState::Stopped {
            return;
        }
        let Some(mut pos) = (match ch {
            Channel::Me => Some(self.me.next),
            Channel::Them => self.them.as_ref().map(|t| t.next),
        }) else {
            return;
        };
        let silence = [0_i16; CHUNK];
        while pos < start {
            let n = (start - pos).min(CHUNK as u64) as usize;
            self.write(ch, pos, &silence[..n]);
            pos += n as u64;
        }
        self.write(ch, start, pcm);
    }

    fn write(&mut self, ch: Channel, start: u64, pcm: &[i16]) {
        let skip = self.is_skipped(start);
        let track = match ch {
            Channel::Me => &mut self.me,
            Channel::Them => match self.them.as_mut() {
                Some(t) => t,
                None => return,
            },
        };
        track.next = track.next.max(start + pcm.len() as u64);
        if skip {
            return;
        }
        match track.sink.write_samples(pcm) {
            Ok(()) => track.written += pcm.len() as u64,
            Err(e) => {
                self.error.get_or_insert(e.kind());
            }
        }
    }

    /// Stops, pads the shorter file with silence so both have the same length, closes the sinks.
    pub fn finish(&mut self) -> io::Result<Summary> {
        if self.state == RecorderState::Stopped {
            return Ok(self.summary());
        }
        self.state = RecorderState::Stopped;
        let target = self.me.written.max(self.them.as_ref().map_or(0, |t| t.written));
        let paused = self.gaps.iter().map(|&(f, t)| t - f).sum::<u64>();
        let mut first_err = None;
        for track in std::iter::once(&mut self.me).chain(self.them.as_mut()) {
            let mut missing = target - track.written;
            let zeros = [0_i16; CHUNK];
            while missing > 0 {
                let n = missing.min(CHUNK as u64) as usize;
                if let Err(e) = track.sink.write_samples(&zeros[..n]) {
                    first_err.get_or_insert(e);
                    break;
                }
                track.written += n as u64;
                missing -= n as u64;
            }
            if let Err(e) = track.sink.finish() {
                first_err.get_or_insert(e);
            }
        }
        let summary = Summary { paused_samples: paused, ..self.summary() };
        match first_err {
            Some(e) => Err(e),
            None => Ok(summary),
        }
    }

    pub fn summary(&self) -> Summary {
        Summary {
            me_samples: self.me.written,
            them_samples: self.them.as_ref().map_or(0, |t| t.written),
            paused_samples: self.gaps.iter().map(|&(f, t)| t - f).sum(),
        }
    }

    pub fn into_sinks(self) -> (S, Option<S>) {
        (self.me.sink, self.them.map(|t| t.sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: u64 = CHUNK as u64;

    fn chunk(v: i16) -> Vec<i16> {
        vec![v; CHUNK]
    }

    fn rec() -> DualWriter<Vec<i16>> {
        DualWriter::new(Vec::new(), Some(Vec::new()))
    }

    #[test]
    fn writes_both_channels_in_order() {
        let mut w = rec();
        for i in 0..4u64 {
            w.push(Channel::Me, i * C, &chunk(1));
            w.push(Channel::Them, i * C, &chunk(2));
        }
        let s = w.finish().unwrap();
        assert_eq!((s.me_samples, s.them_samples), (4 * C, 4 * C));
        let (me, them) = w.into_sinks();
        assert!(me.iter().all(|&v| v == 1) && them.unwrap().iter().all(|&v| v == 2));
    }

    #[test]
    fn pause_skips_the_same_span_on_both_channels() {
        let mut w = rec();
        // 0..2 recorded, pause at chunk 2 while the Them channel lags a chunk behind.
        w.push(Channel::Me, 0, &chunk(1));
        w.push(Channel::Me, C, &chunk(1));
        w.push(Channel::Them, 0, &chunk(2));
        w.pause(2 * C).unwrap();
        assert_eq!(w.state(), RecorderState::Paused);
        w.push(Channel::Them, C, &chunk(2));
        w.push(Channel::Me, 2 * C, &chunk(1));
        w.push(Channel::Them, 2 * C, &chunk(2));
        w.push(Channel::Me, 3 * C, &chunk(1));
        w.push(Channel::Them, 3 * C, &chunk(2));
        w.resume(4 * C).unwrap();
        w.push(Channel::Me, 4 * C, &chunk(7));
        w.push(Channel::Them, 4 * C, &chunk(8));
        let s = w.finish().unwrap();
        assert_eq!(s.paused_samples, 2 * C);
        assert_eq!((s.me_samples, s.them_samples), (3 * C, 3 * C));
        let (me, them) = w.into_sinks();
        assert_eq!(&me[2 * CHUNK..], &chunk(7)[..]);
        assert_eq!(&them.unwrap()[2 * CHUNK..], &chunk(8)[..]);
    }

    #[test]
    fn pause_position_rounds_up_to_a_chunk() {
        let mut w = DualWriter::new(Vec::new(), None);
        w.push(Channel::Me, 0, &chunk(1));
        w.pause(C + 1).unwrap(); // mid-chunk: chunk 1 still recorded
        w.push(Channel::Me, C, &chunk(1));
        w.push(Channel::Me, 2 * C, &chunk(1));
        assert_eq!(w.written(Channel::Me), 2 * C);
    }

    #[test]
    fn state_machine_rejects_bad_transitions() {
        let mut w = rec();
        assert!(w.resume(0).is_err());
        w.pause(0).unwrap();
        assert!(w.pause(0).is_err());
        w.resume(0).unwrap();
        w.finish().unwrap();
        assert_eq!(w.state(), RecorderState::Stopped);
        assert!(w.pause(0).is_err());
        assert!(w.resume(0).is_err());
        // late chunks after stop are ignored, finish is idempotent
        w.push(Channel::Me, 0, &chunk(1));
        assert_eq!(w.finish().unwrap().me_samples, 0);
    }

    #[test]
    fn finish_equalises_lengths() {
        let mut w = rec();
        for i in 0..5u64 {
            w.push(Channel::Me, i * C, &chunk(1));
        }
        w.push(Channel::Them, 0, &chunk(2));
        let s = w.finish().unwrap();
        assert_eq!((s.me_samples, s.them_samples), (5 * C, 5 * C));
        let (_, them) = w.into_sinks();
        let them = them.unwrap();
        assert_eq!(them.len(), 5 * CHUNK);
        assert!(them[CHUNK..].iter().all(|&v| v == 0));
    }

    #[test]
    fn timeline_hole_is_filled_with_silence() {
        let mut w = DualWriter::new(Vec::new(), None);
        w.push(Channel::Me, 0, &chunk(1));
        w.push(Channel::Me, 5 * C, &chunk(2)); // fast-forward over 4 chunks
        assert_eq!(w.written(Channel::Me), 6 * C);
        let (me, _) = w.into_sinks();
        assert!(me[CHUNK..5 * CHUNK].iter().all(|&v| v == 0));
        assert_eq!(me[5 * CHUNK], 2);
    }

    #[test]
    fn mic_only_has_no_them_channel() {
        let mut w = DualWriter::new(Vec::new(), None);
        w.push(Channel::Them, 0, &chunk(2));
        w.push(Channel::Me, 0, &chunk(1));
        let s = w.finish().unwrap();
        assert_eq!((s.me_samples, s.them_samples), (C, 0));
    }

    struct Failing;
    impl SampleSink for Failing {
        fn write_samples(&mut self, _: &[i16]) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::StorageFull, "disk full"))
        }
        fn finish(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn disk_error_is_remembered_and_does_not_panic() {
        let mut w = DualWriter::new(Failing, None);
        w.push(Channel::Me, 0, &chunk(1));
        assert_eq!(w.error(), Some(io::ErrorKind::StorageFull));
        assert!(w.finish().is_err() || w.error().is_some());
    }

    #[test]
    fn wav_sink_roundtrip_and_crash_recovery() {
        use crate::wav::{read_wav, repair_wav, WavWriter};
        let dir = std::env::temp_dir().join(format!("echo-rec-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("me.wav"), dir.join("them.wav"));
        let mut w =
            DualWriter::new(WavWriter::create(&a, 16_000, 1).unwrap(), Some(WavWriter::create(&b, 16_000, 1).unwrap()));
        for i in 0..10u64 {
            w.push(Channel::Me, i * C, &chunk(100));
            w.push(Channel::Them, i * C, &chunk(-100));
        }
        w.finish().unwrap();
        let me = read_wav(&a).unwrap();
        assert_eq!((me.sample_rate, me.channels, me.samples.len()), (16_000, 1, 10 * CHUNK));

        // Crash: header says 0 bytes, data is on disk. repair_wav restores it.
        let crashed = dir.join("crash.wav");
        let mut cw = WavWriter::create(&crashed, 16_000, 1).unwrap();
        cw.write(&vec![5; 16_000]).unwrap();
        std::mem::forget(cw); // no close, no checkpoint: like taskkill /F
        assert_eq!(read_wav(&crashed).map(|a| a.samples.len()).unwrap_or(0), 0);
        repair_wav(&crashed).unwrap();
        assert_eq!(read_wav(&crashed).unwrap().samples.len(), 16_000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
