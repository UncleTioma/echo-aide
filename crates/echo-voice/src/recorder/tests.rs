use std::f64::consts::PI;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use super::gain::{limit_sample, normalize_segment, open_stereo, speech_gain, QuietMeter};
use super::readretry::{read_file_retry, write_json_atomic};
use super::segmenter::{Segmenter, SpeechChunk, SAMPLE_RATE};
use super::service::RecorderService;
use super::source::{resolve_mic_target, CaptureSource, FakeDeviceEnumerator, FakeSource, SourceFactory};
use super::time::Timestamp;
use super::types::{is_valid_id, Meta, RecorderConfig, RecorderEvent, StartOptions, Status, Track};
use super::worker::{drop_live, push_live_item, ActiveRun, LiveItem};
use crate::wav::{read_wav, WavWriter};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("echo_rec_{}_{}_{}", std::process::id(), seq, label));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn signal(ms: usize) -> Vec<i16> {
    let mut out = vec![0_i16; ms * 16];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = (6000.0 * (2.0 * PI * 440.0 * i as f64 / 16000.0).sin()) as i16;
    }
    out
}

fn write_test_track(dir: &Path, name: &str, pcm: &[i16]) {
    let mut w = WavWriter::create(dir.join(name), SAMPLE_RATE, 1).unwrap();
    w.write(pcm).unwrap();
    w.close().unwrap();
}

fn write_meta(dir: &Path, id: &str, meta: &Meta) -> PathBuf {
    let d = dir.join(id);
    fs::create_dir_all(&d).unwrap();
    let bytes = serde_json::to_vec(meta).unwrap();
    fs::write(d.join("meta.json"), bytes).unwrap();
    d
}

fn pcm_bytes(pcm: &[i16]) -> Vec<u8> {
    pcm.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if predicate() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for condition");
}

fn service_config(dir: &Path) -> RecorderConfig {
    let mut cfg = RecorderConfig::new(dir);
    let mic_factory: SourceFactory = Arc::new(|| -> Arc<dyn CaptureSource> {
        let mut pcm = vec![0_i16; 16_000];
        pcm.extend(signal(2000));
        pcm.extend(vec![0_i16; 60 * 16_000]);
        Arc::new(
            FakeSource::new(pcm)
                .with_block_size(1600)
                .with_interval(Duration::from_millis(1))
                .with_hold_open(true),
        )
    });
    cfg.mic_factory = Some(mic_factory);
    cfg.max_minutes = 240;
    cfg.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));
    cfg
}

// ---- audio_bytes_test.go ----

#[test]
fn get_reports_real_audio_size_even_when_track_was_marked_unavailable() {
    let tmp = TempDirGuard::new("audio_bytes");
    let svc = RecorderService::new(RecorderConfig::new(tmp.path()));
    let id = "20261113-221929-2727";
    let d = write_meta(
        tmp.path(),
        id,
        &Meta {
            id: id.into(),
            tracks: vec![
                Track { id: "mic".into(), file: "mic.wav".into(), available: false, ..Default::default() },
                Track { id: "system".into(), file: "system.wav".into(), available: true, ..Default::default() },
                Track { id: "bad".into(), file: "../outside.wav".into(), available: true, ..Default::default() },
            ],
            ..Default::default()
        },
    );
    fs::write(d.join("mic.wav"), vec![0_u8; 1000]).unwrap();
    fs::write(d.join("system.wav"), vec![0_u8; 500]).unwrap();

    let (m, _) = svc.get(id).unwrap();
    assert_eq!(m.audio_bytes, 1500);
}

#[test]
fn get_reports_no_audio_bytes_after_audio_deleted() {
    let tmp = TempDirGuard::new("audio_deleted");
    let svc = RecorderService::new(RecorderConfig::new(tmp.path()));
    let id = "20261113-221930-2728";
    let d = write_meta(
        tmp.path(),
        id,
        &Meta {
            id: id.into(),
            audio_deleted: true,
            audio_bytes: 99,
            tracks: vec![Track { id: "mic".into(), file: "mic.wav".into(), ..Default::default() }],
            ..Default::default()
        },
    );
    fs::write(d.join("mic.wav"), vec![0_u8; 1000]).unwrap();

    let (m, _) = svc.get(id).unwrap();
    assert_eq!(m.audio_bytes, 0);
}

// ---- recorder_test.go: segmenter ----

#[test]
fn segmenter_silence_and_boundaries() {
    let mut s = Segmenter::new(false);
    let mut pcm = vec![0_i16; 16_000];
    pcm.extend(signal(1800));
    pcm.extend(vec![0_i16; 16_000]);

    let mut chunks = s.push(&pcm);
    chunks.extend(s.flush());
    assert_eq!(chunks.len(), 1);
    let c = &chunks[0];
    assert!((650..=800).contains(&c.start_ms), "start={}", c.start_ms);
    let end = c.start_ms + (c.pcm.len() as i64) / 16;
    assert!((2940..=3090).contains(&end), "end={end}");

    let mut short = signal(100);
    short.extend(vec![0_i16; 16_000]);
    assert!(Segmenter::new(false).push(&short).is_empty(), "short burst retained");
}

#[test]
fn segmenter_max_and_noise() {
    for final_pass in [false, true] {
        let mut s = Segmenter::new(final_pass);
        let mut pcm = vec![0_i16; 16_000];
        pcm.extend(signal(65_000));
        let mut chunks = s.push(&pcm);
        chunks.extend(s.flush());
        assert!(chunks.len() >= 3, "continuous speech lost: {}", chunks.len());
        let max_ms = if final_pass { 30_000 } else { 20_010 };
        for c in chunks {
            assert!((c.pcm.len() as i64) / 16 <= max_ms, "oversize {}", c.pcm.len() / 16);
        }
    }

    let noise: Vec<i16> = (0..(16_000 * 20)).map(|i| (60.0 * (i as f64).sin()) as i16).collect();
    assert!(Segmenter::new(false).push(&noise).is_empty(), "noise retained");
}

// ---- recorder_test.go: service lifecycle, recovery, stereo, live lag, autostop ----

#[test]
fn service_lifecycle_and_equal_tracks() {
    let tmp = TempDirGuard::new("lifecycle");
    let mut cfg = service_config(tmp.path());
    cfg.system_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        Arc::new(FakeSource::new(signal(1000)).with_block_size(1600).with_interval(Duration::from_millis(1)))
    }));
    cfg.create_chat = Some(Arc::new(|_| Ok("chat".to_string())));

    let events = Arc::new(Mutex::new(Vec::new()));
    let ev_sink = Arc::clone(&events);
    cfg.emit = Some(Arc::new(move |ev| {
        if let Ok(mut g) = ev_sink.lock() {
            g.push(ev);
        }
    }));

    let svc = RecorderService::new(cfg);
    let m = svc.start(StartOptions { system_audio: true, ..Default::default() }).unwrap();
    assert!(svc.start(StartOptions::default()).is_err(), "duplicate start should fail");

    wait_until(|| svc.state().elapsed_ms >= 3000);

    svc.pause().unwrap();
    let before = svc.state().elapsed_ms;
    std::thread::sleep(Duration::from_millis(15));
    assert_eq!(svc.state().elapsed_ms, before, "paused time advanced");

    svc.resume().unwrap();
    let stopped = svc.stop().unwrap();
    assert_eq!(stopped.status, Status::Done);

    let (final_meta, _) = svc.get(&m.id).unwrap();
    assert_eq!(final_meta.status, Status::Done);
    assert_eq!(final_meta.chat_session_id, "chat");

    let mic_size = fs::metadata(tmp.path().join(&m.id).join("mic.wav")).unwrap().len();
    let sys_size = fs::metadata(tmp.path().join(&m.id).join("system.wav")).unwrap().len();
    assert_eq!(mic_size, sys_size, "track lengths differ");
    assert!(mic_size > 44);
    assert!(events.lock().unwrap().iter().any(|e| matches!(e, RecorderEvent::Done(_))));
}

#[test]
fn recovery_cleanup_and_failures() {
    let tmp = TempDirGuard::new("recovery");
    let cfg = service_config(tmp.path());
    let svc = RecorderService::new(cfg);
    let id = "20260101-120000-ab12";
    let d = tmp.path().join(id);
    fs::create_dir_all(&d).unwrap();

    // Simulate a crash (taskkill /F): WavWriter wrote samples without closing or checkpointing.
    let mut cw = WavWriter::create(d.join("mic.wav"), SAMPLE_RATE, 1).unwrap();
    cw.write(&signal(500)).unwrap();
    std::mem::forget(cw);
    assert_eq!(read_wav(d.join("mic.wav")).map(|a| a.samples.len()).unwrap_or(0), 0);

    let old_started = Timestamp::now().sub_days(10);
    let m = Meta {
        id: id.into(),
        started_at: old_started,
        status: Status::Recording,
        tracks: vec![Track { id: "mic".into(), file: "mic.wav".into(), available: true, ..Default::default() }],
        ..Default::default()
    };
    svc.save_meta_for_test(&m).unwrap();

    let recovered = svc.recover().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, Status::Interrupted);

    let (got, _) = svc.get(id).unwrap();
    assert_eq!(got.status, Status::Interrupted);
    assert_eq!(got.duration_ms, 500);
    assert_eq!(read_wav(d.join("mic.wav")).unwrap().samples.len(), 8000);

    svc.cleanup_audio(5).unwrap();
    let (after_cleanup, _) = svc.get(id).unwrap();
    assert!(after_cleanup.audio_deleted, "audio retained");
    assert!(svc.validate_retranscribe(id).is_err(), "deleted audio accepted");

    let mut low_disk = service_config(tmp.path());
    low_disk.free_bytes = Some(Arc::new(|_| Ok(100)));
    assert!(RecorderService::new(low_disk).start(StartOptions::default()).is_err(), "low disk accepted");

    let mut disk_err = service_config(tmp.path());
    disk_err.free_bytes = Some(Arc::new(|_| Err(io::Error::other("disk"))));
    assert!(RecorderService::new(disk_err).start(StartOptions::default()).is_err(), "disk failure ignored");
}

#[test]
fn virtual_stereo_ranges_and_traversal() {
    let tmp = TempDirGuard::new("stereo");
    let svc = RecorderService::new(service_config(tmp.path()));
    let id = "20261113-120000-ab12";
    let d = tmp.path().join(id);
    fs::create_dir_all(&d).unwrap();

    write_test_track(&d, "mic.wav", &[123, 456]);
    svc.save_meta_for_test(&Meta { id: id.into(), ..Default::default() }).unwrap();

    let mut r = open_stereo(&d).unwrap();
    let mut all = Vec::new();
    r.read_to_end(&mut all).unwrap();
    assert_eq!(all.len(), 52);
    let first_l = u16::from_le_bytes([all[44], all[45]]);
    let first_r = u16::from_le_bytes([all[46], all[47]]);
    assert_ne!(first_l, 0);
    assert_eq!(first_l, first_r);

    for start in 0..all.len() {
        r.seek(SeekFrom::Start(start as u64)).unwrap();
        let mut part = Vec::new();
        r.read_to_end(&mut part).unwrap();
        assert_eq!(part, all[start..], "seek {start}");
    }

    assert!(svc.get("../audio.wav").is_err());
    assert!(svc.get("invalid").is_err());
    assert!(!is_valid_id("../outside"));
    assert!(!is_valid_id("20261113-120000-AB12"));
    assert!(is_valid_id(id));
}

#[test]
fn live_lag_drops_queued_pcm() {
    let tmp = TempDirGuard::new("live_lag");
    let cfg = service_config(tmp.path());
    let mut run = ActiveRun {
        _activity: None,
        quiet: QuietMeter::default(),
        meta: Meta { id: "20261113-120000-ab12".into(), status: Status::Recording, ..Default::default() },
        tracks: Default::default(),
        last: Vec::new(),
        live_queue: Default::default(),
        live_stopped: false,
        stopping: false,
        cfg,
        stop_signal: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
        capture_threads: Vec::new(),
        monitor_thread: None,
    };

    for i in 0..33 {
        push_live_item(
            &mut run,
            LiveItem {
                track: "mic".into(),
                chunk: SpeechChunk { start_ms: i * 100, pcm: signal(500), speech_ms: 500 },
                queued: Timestamp::now(),
            },
        );
    }
    assert!(run.meta.live_lagging);
    assert!(run.live_stopped);
    assert!(run.live_queue.is_empty());

    drop_live(&mut run);
    assert!(run.live_stopped);
}

#[test]
fn recorded_duration_autostop() {
    let tmp = TempDirGuard::new("autostop");
    let mut cfg = service_config(tmp.path());
    cfg.max_minutes = 1;
    cfg.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        Arc::new(
            FakeSource::new(vec![0_i16; 61 * 16_000])
                .with_block_size(1600)
                .with_interval(Duration::ZERO)
                .with_hold_open(true),
        )
    }));
    let notified = Arc::new(Mutex::new(Vec::<String>::new()));
    let n2 = Arc::clone(&notified);
    cfg.notify = Some(Arc::new(move |msg| {
        n2.lock().unwrap().push(msg.to_string());
    }));

    let svc = RecorderService::new(cfg);
    let m = svc.start(StartOptions::default()).unwrap();
    wait_until(|| svc.get(&m.id).is_ok_and(|(meta, _)| meta.status == Status::Done));
    wait_until(|| !notified.lock().unwrap().is_empty());
    assert!(svc.state().id.is_empty(), "duration limit did not stop capture");
}

// ---- gain_test.go ----

#[test]
fn playback_normalizes_and_caches() {
    let tmp = TempDirGuard::new("gain_cache");
    let pcm: Vec<i16> = (0..16_000)
        .map(|i| (0.01 * std::f64::consts::SQRT_2 * 32768.0 * (2.0 * PI * 440.0 * i as f64 / 16000.0).sin()) as i16)
        .collect();
    write_test_track(tmp.path(), "mic.wav", &pcm);
    let before = fs::read(tmp.path().join("mic.wav")).unwrap();

    let mut r = open_stereo(tmp.path()).unwrap();
    let mut all = Vec::new();
    r.read_to_end(&mut all).unwrap();
    drop(r);

    let mut sum = 0.0_f64;
    for chunk in all[44..].as_chunks::<4>().0 {
        let v = f64::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32768.0;
        sum += v * v;
        assert_eq!(&chunk[0..2], &chunk[2..4], "unequal channels");
    }
    let db = 20.0 * (sum / pcm.len() as f64).sqrt().log10();
    assert!((db + 20.0).abs() <= 3.0, "loudness {db:.2} dBFS");

    let cached = fs::read(tmp.path().join("playback.json")).unwrap();
    let r2 = open_stereo(tmp.path()).unwrap();
    drop(r2);
    let again = fs::read(tmp.path().join("playback.json")).unwrap();
    assert_eq!(cached, again, "gain cache changed");

    let after = fs::read(tmp.path().join("mic.wav")).unwrap();
    assert_eq!(before, after, "source changed");
}

#[test]
fn playback_mix_and_unaligned_ranges() {
    let tmp = TempDirGuard::new("gain_mix");
    write_test_track(tmp.path(), "mic.wav", &[1000, 0, 3000]);
    write_test_track(tmp.path(), "system.wav", &[0, 2000, 0]);

    let mut r = open_stereo(tmp.path()).unwrap();
    let mut all = Vec::new();
    r.read_to_end(&mut all).unwrap();

    for chunk in all[44..].as_chunks::<4>().0 {
        assert_ne!(u16::from_le_bytes([chunk[0], chunk[1]]), 0, "missing mixed track");
        assert_eq!(&chunk[0..2], &chunk[2..4]);
    }
    for offset in 0..all.len() {
        r.seek(SeekFrom::Start(offset as u64)).unwrap();
        let mut part = Vec::new();
        r.read_to_end(&mut part).unwrap();
        assert_eq!(part, all[offset..], "range {offset}");
    }

    assert_eq!(speech_gain(&[0.5, 0.6]), 1.0, "loud audio amplified");
    assert!(speech_gain(&[0.005, 0.005]) <= 16.0, "excess gain");
    assert!(limit_sample(100.0) > 0 && limit_sample(-100.0) < 0);
}

#[test]
fn normalize_segments() {
    let quiet = [-100_i16, 0, 100];
    let copy_quiet = quiet.to_vec();
    let out = normalize_segment(&quiet);
    assert!(out[2] > 100 && out[2] <= 3163);
    assert_eq!(pcm_bytes(&quiet), pcm_bytes(&copy_quiet));

    let loud = [-20_000_i16, 20_000];
    assert_eq!(pcm_bytes(&loud), pcm_bytes(&normalize_segment(&loud)));
}

#[test]
fn quiet_mic_injected_clock() {
    let mut m = QuietMeter::default();
    let start = UNIX_EPOCH + Duration::from_secs(100);
    for i in 0..=100_u64 {
        let p = if i.is_multiple_of(2) { vec![200_i16; 1600] } else { vec![0_i16; 1600] };
        let quiet = m.push(&p, start + Duration::from_millis(i * 100));
        if i < 100 {
            assert!(!quiet, "warning before 10s at step {i}");
        } else {
            assert!(quiet, "quiet speech not detected");
        }
    }
    m.reset();
    assert!(!m.push(&vec![0_i16; 160_000], start + Duration::from_secs(60)));
}

#[test]
fn quiet_mic_continuous_speech_and_recovery() {
    let mut meter = QuietMeter::default();
    let start = UNIX_EPOCH + Duration::from_secs(100);
    let quiet_block = vec![200_i16; 1600];
    for i in 0..=100_u64 {
        meter.push(&quiet_block, start + Duration::from_millis(i * 100));
    }
    assert!(meter.push(&quiet_block, start + Duration::from_millis(10_100)));

    let loud_block = vec![2000_i16; 1600];
    let mut quiet = true;
    for i in 102..=202_u64 {
        quiet = meter.push(&loud_block, start + Duration::from_millis(i * 100));
    }
    assert!(!quiet, "guidance did not clear after loud speech");
}

// ---- bar_test.go ----

#[test]
fn bar_snapshot_tracks_final_progress_and_returns_copies() {
    let tmp = TempDirGuard::new("bar_snapshot");
    let svc = RecorderService::new(RecorderConfig::new(tmp.path()));

    let older = Meta {
        id: "older".into(),
        status: Status::Transcribing,
        progress: 0.42,
        started_at: Timestamp::from_unix(1, 0),
        tracks: vec![Track { id: "mic".into(), device: "Mic".into(), ..Default::default() }],
        ..Default::default()
    };
    svc.insert_final_for_test(older.clone());
    svc.insert_final_for_test(Meta {
        id: "newer".into(),
        status: Status::Transcribing,
        started_at: Timestamp::from_unix(2, 0),
        ..Default::default()
    });
    svc.insert_final_for_test(Meta { id: "done".into(), status: Status::Done, ..Default::default() });

    let (final_meta, tracks) = svc.bar_snapshot();
    let mut final_meta = final_meta.expect("expected transcribing meta");
    assert_eq!(final_meta.id, older.id);
    assert!((final_meta.progress - 0.42).abs() < 1e-9);
    assert!(tracks.is_none());

    final_meta.tracks[0].device = "changed".into();
    final_meta.title = "changed".into();
    let (next, _) = svc.bar_snapshot();
    let next = next.unwrap();
    assert_eq!(next.tracks[0].device, "Mic");
    assert_eq!(next.title, "");

    svc.remove_final_for_test(&older.id);
    svc.remove_final_for_test("newer");
    let (after, _) = svc.bar_snapshot();
    assert!(after.is_none(), "finished jobs must not appear as transcribing");
}

// ---- more coverage ----

#[test]
fn service_editing_bluetooth_notes_and_error_paths() {
    let tmp = TempDirGuard::new("ops");
    let mut cfg = service_config(tmp.path());
    cfg.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        Arc::new(
            FakeSource::new(signal(200))
                .with_device_name("Headset")
                .with_dropped_ms(1200)
                .with_reconnected(true)
                .with_hold_open(true),
        )
    }));
    cfg.system_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        Arc::new(FakeSource::new(Vec::new()).with_start_error("loopback unavailable"))
    }));

    let chat_updates = Arc::new(Mutex::new(Vec::<String>::new()));
    let cu = Arc::clone(&chat_updates);
    cfg.update_chat = Some(Arc::new(move |m, _| {
        cu.lock().unwrap().push(m.title.clone());
    }));

    let svc = RecorderService::new(cfg);
    let m = svc.start(StartOptions { system_audio: true, source: "call".into(), call_app: "Zoom".into() }).unwrap();
    assert!(m.title.contains("Zoom"));
    assert!(m.error.contains("loopback unavailable"));

    let st = svc.state();
    assert_eq!(st.notes.len(), 1);
    assert!(st.notes[0].contains("1.2"));

    let (final_meta, active_tracks) = svc.bar_snapshot();
    assert!(final_meta.is_none());
    assert_eq!(active_tracks.unwrap().len(), 2);

    assert!(svc.delete(&m.id).is_err());

    let done = svc.stop().unwrap();
    assert_eq!(done.dropped_ms, 1200);
    assert_eq!(done.notes.len(), 1);

    svc.rename(&m.id, "Weekly Sync").unwrap();
    svc.rename_speaker(&m.id, "mic", "Olena").unwrap();
    svc.set_chat_session(&m.id, "chat-42").unwrap();
    let (got, _) = svc.get(&m.id).unwrap();
    assert_eq!(got.title, "Weekly Sync");
    assert_eq!(got.tracks[0].label, "Olena");
    assert_eq!(got.chat_session_id, "chat-42");
    assert_eq!(chat_updates.lock().unwrap().len(), 2);

    svc.delete(&m.id).unwrap();
    assert!(svc.get(&m.id).is_err());
}

#[test]
fn read_retry_and_atomic_json_roundtrip() {
    let tmp = TempDirGuard::new("json_retry");
    let path = tmp.path().join("meta.json");
    let meta = Meta { id: "20261226-101010-abcd".into(), title: "Test".into(), ..Default::default() };
    write_json_atomic(&path, &meta).unwrap();
    let bytes = read_file_retry(&path).unwrap();
    let decoded: Meta = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(decoded.id, meta.id);
    assert_eq!(decoded.title, "Test");
    assert!(read_file_retry(&tmp.path().join("missing.json")).is_err());
}

#[cfg(windows)]
#[test]
fn windows_free_disk_bytes_returns_positive() {
    let free = crate::capture::sys::free_disk_bytes(&std::env::temp_dir()).unwrap();
    assert!(free > 0);
}

#[test]
fn activity_is_on_exactly_while_recording() {
    let tmp = TempDirGuard::new("activity");
    let svc = RecorderService::new(service_config(tmp.path()));
    let activity = svc.activity();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    activity.subscribe(move |on| log.lock().unwrap().push(on));
    assert!(!activity.is_active());
    svc.start(StartOptions::default()).unwrap();
    assert!(activity.is_active());
    assert!(svc.start(StartOptions::default()).is_err());
    svc.pause().unwrap();
    assert!(activity.is_active(), "a paused recording still mutes");
    svc.stop().unwrap();
    assert!(!activity.is_active());
    assert_eq!(*seen.lock().unwrap(), [true, false]);

    // A start that fails leaves the flag off.
    let broken = RecorderService::new(RecorderConfig::new(tmp.path()));
    assert!(broken.start(StartOptions::default()).is_err());
    assert!(!broken.activity().is_active());
}

#[test]
fn device_enumerator_resolves_saved_or_falls_back_with_notice() {
    use echo_core::voice::MicDevice;

    let enumerator = FakeDeviceEnumerator::new(vec![
        MicDevice { id: "desk".into(), name: "Desk Mic".into(), is_default: false },
        MicDevice { id: "usb".into(), name: "USB Mic".into(), is_default: true },
    ]);

    let auto = resolve_mic_target(&enumerator, None).unwrap();
    assert_eq!(auto.endpoint_id, None);
    assert_eq!(auto.active_name, "USB Mic");
    assert!(!auto.fell_back_to_default);

    let chosen = resolve_mic_target(&enumerator, Some("desk")).unwrap();
    assert_eq!(chosen.endpoint_id.as_deref(), Some("desk"));
    assert_eq!(chosen.active_name, "Desk Mic");
    assert!(!chosen.fell_back_to_default);

    let missing = resolve_mic_target(&enumerator, Some("gone")).unwrap();
    assert_eq!(missing.endpoint_id, None);
    assert_eq!(missing.active_name, "USB Mic");
    assert!(missing.fell_back_to_default);
    let note = missing.fallback_note.expect("fallback note");

    enumerator.set_devices(Vec::new());
    assert!(resolve_mic_target(&enumerator, None).is_err());

    let tmp = TempDirGuard::new("fallback_note");
    let notified = Arc::new(Mutex::new(Vec::<String>::new()));
    let n_log = Arc::clone(&notified);
    let mut cfg = service_config(tmp.path());
    cfg.notify = Some(Arc::new(move |msg| n_log.lock().unwrap().push(msg.to_string())));
    cfg.mic_factory = Some(Arc::new(move || -> Arc<dyn CaptureSource> {
        Arc::new(
            FakeSource::new(signal(200))
                .with_hold_open(true)
                .with_device_name("USB Mic")
                .with_fallback_note(note.clone()),
        )
    }));

    let svc = RecorderService::new(cfg);
    let meta = svc.start(StartOptions::default()).unwrap();
    assert_eq!(meta.tracks[0].device, "USB Mic");
    assert_eq!(meta.notes.len(), 1);
    assert_eq!(svc.state().notes.len(), 1);
    assert_eq!(notified.lock().unwrap().len(), 1);
    let done = svc.stop().unwrap();
    assert_eq!(done.notes.len(), 1);
}
