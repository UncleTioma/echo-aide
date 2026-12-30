//! Public API end to end without hardware: two capture cores with fake endpoints feeding the
//! dual recorder into real WAV files, with the microphone lost and recovered mid-recording.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use echo_voice::capture::core::{CaptureCore, CoreOptions, Endpoint, EndpointError, Packet, SharedState};
use echo_voice::capture::recorder::{Channel, DualWriter};
use echo_voice::capture::CaptureEvent;
use echo_voice::wav::{read_wav, WavWriter};

#[derive(Default)]
struct Feed {
    packets: VecDeque<Packet>,
    lost: bool,
}

struct Fake(Arc<Mutex<Feed>>);

impl Endpoint for Fake {
    fn id(&self) -> String {
        "fake".into()
    }
    fn name(&self) -> String {
        "Fake".into()
    }
    fn drain(&mut self, out: &mut Vec<Packet>) -> Result<(), EndpointError> {
        let mut f = self.0.lock().unwrap();
        out.extend(f.packets.drain(..));
        if std::mem::take(&mut f.lost) {
            return Err(EndpointError { message: "invalidated".into(), invalidated: true });
        }
        Ok(())
    }
}

/// 100 ns ticks in 10 ms.
const STEP: u64 = 100_000;

#[test]
fn recording_survives_a_lost_microphone_and_keeps_channels_aligned() {
    let dir = std::env::temp_dir().join(format!("echo-pipeline-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (me_path, them_path) = (dir.join("me.wav"), dir.join("them.wav"));
    let mut writer = DualWriter::new(
        WavWriter::create(&me_path, 16_000, 1).unwrap(),
        Some(WavWriter::create(&them_path, 16_000, 1).unwrap()),
    );

    let feeds = [Arc::new(Mutex::new(Feed::default())), Arc::new(Mutex::new(Feed::default()))];
    let mut cores = [
        CaptureCore::<Fake>::new(0, CoreOptions::microphone(), Arc::new(SharedState::default())),
        CaptureCore::<Fake>::new(0, CoreOptions::loopback(), Arc::new(SharedState::default())),
    ];

    // 3 s. The mic is lost at 1.0 s; both sources hear a click at 2.0 s.
    for i in 0..300u64 {
        let now = (i + 1) * STEP;
        for (n, feed) in feeds.iter().enumerate() {
            let mut f = feed.lock().unwrap();
            let v = if i == 200 { 0.5 } else { 0.01 };
            // A lost device buffers nothing; the loopback only delivers while something plays.
            if (n == 0 && !(101..140).contains(&i)) || i == 200 {
                f.packets.push_back(Packet { qpc: Some(i * STEP), samples: vec![v; 160] });
            }
            if n == 0 && i == 100 {
                f.lost = true;
            }
        }
        for (n, core) in cores.iter_mut().enumerate() {
            let ch = if n == 0 { Channel::Me } else { Channel::Them };
            let feed = feeds[n].clone();
            core.step(now, &mut || Ok(vec![Fake(feed.clone())]), &mut |e| {
                if let CaptureEvent::Chunk { start, pcm } = e {
                    writer.push(ch, start, &pcm);
                }
            });
        }
    }
    for (n, core) in cores.iter_mut().enumerate() {
        let ch = if n == 0 { Channel::Me } else { Channel::Them };
        core.flush(300 * STEP, &mut |e| {
            if let CaptureEvent::Chunk { start, pcm } = e {
                writer.push(ch, start, &pcm);
            }
        });
    }
    let summary = writer.finish().unwrap();
    assert_eq!(summary.me_samples, summary.them_samples);

    let (me, them) = (read_wav(&me_path).unwrap().samples, read_wav(&them_path).unwrap().samples);
    assert_eq!(me.len(), them.len());
    assert!((me.len() as i64 - 48_000).abs() <= 480, "3 s recorded, got {}", me.len());
    let click = |s: &[i16]| s.iter().position(|&v| v > 10_000);
    assert_eq!(click(&me), Some(32_000), "mic click at 2.0 s after the reconnect");
    assert_eq!(click(&them), Some(32_000), "loopback click at 2.0 s");
    let _ = std::fs::remove_dir_all(&dir);
}
