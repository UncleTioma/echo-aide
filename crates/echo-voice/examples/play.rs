//! Plays a quiet tone, interrupts it and measures how fast the sound really stops by
//! recording the loopback at the same time. `--recording` plays `.work/rec-*.wav` in stereo.

#[cfg(windows)]
fn main() {
    use echo_voice::capture::session::{CaptureConfig, CaptureHandle};
    use echo_voice::capture::sys::qpc_now;
    use echo_voice::capture::wasapi::CaptureKind;
    use echo_voice::capture::CaptureEvent;
    use echo_voice::playback::{PlayRequest, Player, PlayerEvent};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    let (tx, rx) = channel::<(PlayerEvent, Instant)>();
    let player = Player::new(move |e| {
        let _ = tx.send((e, Instant::now()));
    })
    .expect("player");

    if std::env::args().any(|a| a == "--recording") {
        let req = PlayRequest::recording(".work/rec-me.wav", ".work/rec-them.wav").expect("open recording");
        let t = Instant::now();
        player.play(req);
        for (e, at) in rx.iter() {
            println!("{:>6} ms  {e:?}", at.duration_since(t).as_millis());
            if matches!(e, PlayerEvent::Finished | PlayerEvent::Stopped | PlayerEvent::Failed(_)) {
                break;
            }
        }
        return;
    }

    let origin = qpc_now();
    let (ctx, crx) = channel::<(u64, Vec<i16>)>();
    let loopback =
        CaptureHandle::start(CaptureConfig { kind: CaptureKind::Loopback, device: None, origin }, move |e| {
            if let CaptureEvent::Chunk { start, pcm } = e {
                let _ = ctx.send((start, pcm));
            }
        })
        .expect("loopback");
    std::thread::sleep(Duration::from_millis(500));

    let rate = 22_050_u32;
    let tone: Vec<i16> = (0..rate * 4)
        .map(|i| ((f64::from(i) * 440.0 * std::f64::consts::TAU / f64::from(rate)).sin() * 1600.0) as i16)
        .collect();
    let asked = Instant::now();
    player.play(PlayRequest::pcm(tone, rate, 1));
    std::thread::sleep(Duration::from_millis(1500));
    let stop_pos = (qpc_now() - origin) / 625;
    let stop_at = Instant::now();
    player.stop();
    for _ in 0..2 {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok((PlayerEvent::Stopped, at)) => {
                println!("Stopped event {:.1} ms after stop()", at.duration_since(stop_at).as_secs_f64() * 1000.0)
            }
            Ok((e, at)) => println!("{e:?} {} ms after play()", at.duration_since(asked).as_millis()),
            Err(_) => println!("no event"),
        }
    }
    std::thread::sleep(Duration::from_millis(600));
    loopback.stop();

    let (mut first, mut last) = (None, None);
    for (start, pcm) in crx.try_iter() {
        for (i, v) in pcm.iter().enumerate() {
            if v.unsigned_abs() > 200 {
                let p = start + i as u64;
                first.get_or_insert(p);
                last = Some(p);
            }
        }
    }
    match (first, last) {
        (Some(f), Some(l)) => println!(
            "loopback: sound from {:.3} s to {:.3} s; stop() at {:.3} s; sound ended {:.1} ms after stop()",
            f as f64 / 16000.0,
            l as f64 / 16000.0,
            stop_pos as f64 / 16000.0,
            (l as f64 - stop_pos as f64) / 16.0
        ),
        _ => println!("loopback heard nothing (muted or no output device)"),
    }

    // Dropping the player in the middle of a sound must not hang.
    player.play(PlayRequest::pcm(vec![0; rate as usize * 10], rate, 1));
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    drop(player);
    println!("drop while playing took {} ms", t.elapsed().as_millis());
}

#[cfg(not(windows))]
fn main() {}
