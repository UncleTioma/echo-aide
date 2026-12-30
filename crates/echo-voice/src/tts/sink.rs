//! The speaker's sink on the WASAPI player.

use std::sync::{Arc, Mutex};

use super::{AudioSink, Clip, DoneFn, TtsError};
use crate::playback::{BufferSource, PcmSource, PlayRequest, Player};

/// Reports when the player lets go of the clip: played out, stopped, replaced or failed.
struct Notify {
    inner: BufferSource,
    exhausted: bool,
    done: Option<DoneFn>,
}

impl PcmSource for Notify {
    fn fill(&mut self, dst: &mut [i16]) -> usize {
        let n = self.inner.fill(dst);
        // Mono: one sample per frame. Fewer than fit is the end of the source.
        self.exhausted |= n < dst.len();
        n
    }
}

impl Drop for Notify {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            done(self.exhausted);
        }
    }
}

pub struct PlayerSink {
    player: Mutex<Player>,
}

impl PlayerSink {
    pub fn new() -> Result<Arc<Self>, TtsError> {
        let player = Player::new(|_| {}).map_err(|e| TtsError::Playback(e.to_string()))?;
        Ok(Arc::new(Self { player: Mutex::new(player) }))
    }
}

impl AudioSink for PlayerSink {
    fn play(&self, clip: Clip, done: DoneFn) {
        // Piper voices are mono; a stereo clip keeps its left channel, `fill` relies on it.
        let (rate, channels) = (clip.rate, clip.channels);
        let samples =
            if channels == 2 { clip.samples.as_chunks::<2>().0.iter().map(|f| f[0]).collect() } else { clip.samples };
        let source = Notify { inner: BufferSource::new(samples, 1), exhausted: false, done: Some(done) };
        let req = PlayRequest::new(Box::new(source), rate, 1);
        self.player.lock().unwrap_or_else(|e| e.into_inner()).play(req);
    }

    fn stop(&self) {
        self.player.lock().unwrap_or_else(|e| e.into_inner()).stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn done_tells_a_finished_clip_from_a_cut_one() {
        for (reads, want) in [(1, false), (3, true)] {
            let (tx, rx) = mpsc::channel();
            let done: DoneFn = Box::new(move |ok| tx.send(ok).unwrap());
            let mut source = Notify { inner: BufferSource::new(vec![0; 250], 1), exhausted: false, done: Some(done) };
            let mut buf = [0; 100];
            (0..reads).for_each(|_| _ = source.fill(&mut buf));
            drop(source);
            assert_eq!(rx.try_recv(), Ok(want));
        }
    }

    /// Needs a render device; plays silence. Run with `cargo test -p echo-voice -- --ignored`.
    #[test]
    #[ignore = "needs an audio output device"]
    fn real_device_stops_within_100ms() {
        let sink = PlayerSink::new().unwrap();
        let (tx, rx) = mpsc::channel();
        let clip = Clip { samples: vec![0; 22_050 * 3], rate: 22_050, channels: 1 };
        sink.play(clip, Box::new(move |ok| tx.send(ok).unwrap()));
        std::thread::sleep(Duration::from_millis(500));
        let t = Instant::now();
        sink.stop();
        assert!(!rx.recv_timeout(Duration::from_secs(2)).unwrap(), "stopped before the end");
        println!("player released the clip {:?} after stop", t.elapsed());
        assert!(t.elapsed() <= Duration::from_millis(100));
        let (tx, rx) = mpsc::channel();
        let clip = Clip { samples: vec![0; 2205], rate: 22_050, channels: 1 };
        sink.play(clip, Box::new(move |ok| tx.send(ok).unwrap()));
        assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "played to the end");
    }
}
