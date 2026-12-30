use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::recorder::{
    CaptureSource, FakeSource, LiveItem, Meta, RecorderConfig, RecorderEvent, Segment, StartOptions, Status, Timestamp,
    Track, SAMPLE_RATE,
};
use crate::sanitizer::is_hallucination;
use crate::stt::{BatchTranscriber, CancelToken, SttError};
use crate::wav::WavWriter;

use super::library::{format_duration_ms, import_recordings, summarize_recording};
use super::player::{ChannelMute, DictaphonePlayer, PlaybackBackend, PlaybackEvent, PlayerStatus, StereoTrackSource};
use super::service::{DictaphoneConfig, DictaphoneService, LiveHub, LIVE_QUEUE_CAP};
use super::transcribe::{deduplicate_echo, merge_segments_by_time, recognize_items, scan_wav};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("echo_dict_{}_{}_{}", std::process::id(), seq, label));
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

fn write_mono_wav(dir: &Path, name: &str, pcm: &[i16]) {
    let mut w = WavWriter::create(dir.join(name), SAMPLE_RATE, 1).unwrap();
    w.write(pcm).unwrap();
    w.close().unwrap();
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

struct FakeBatch {
    calls: AtomicUsize,
    reply: String,
    err: Option<SttError>,
}

impl FakeBatch {
    fn new(reply: &str) -> Self {
        Self { calls: AtomicUsize::new(0), reply: reply.into(), err: None }
    }
}

impl BatchTranscriber for FakeBatch {
    fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError> {
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        if let Some(err) = &self.err {
            return Err(err.clone());
        }
        Ok(vec![self.reply.clone(); wavs.len()])
    }
}

#[test]
fn echo_deduplication_hallucination_and_time_merge() {
    assert!(is_hallucination("Дякую за перегляд!", 600));
    assert!(!is_hallucination("Дякую за перегляд!", 2500));

    let segs = vec![
        Segment {
            track: "mic".into(), start_ms: 0, end_ms: 2000, text: "Ми домовились про зустріч завтра".into()
        },
        Segment {
            track: "system".into(),
            start_ms: 100,
            end_ms: 2100,
            text: "Ми домовились про зустріч завтра".into(),
        },
        Segment { track: "mic".into(), start_ms: 3000, end_ms: 4000, text: "Добре".into() },
        Segment { track: "mic".into(), start_ms: 4500, end_ms: 5200, text: "домовились".into() },
    ];
    let deduped = deduplicate_echo(&segs);
    assert_eq!(deduped.len(), 3);
    assert_eq!(deduped[0].track, "system");

    let merged = merge_segments_by_time(&segs);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].track, "system");
    assert_eq!(merged[1].track, "mic");
    assert_eq!(merged[1].text, "Добре домовились");
    assert_eq!(merged[1].end_ms, 5200);
}

#[test]
fn dictaphone_lifecycle_final_transcription_and_progress() {
    let tmp = TempDirGuard::new("lifecycle");
    let mut rec = RecorderConfig::new(tmp.path());
    rec.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        let mut pcm = vec![0_i16; 16_000];
        pcm.extend(signal(2000));
        pcm.extend(vec![0_i16; 60 * 16_000]);
        Arc::new(
            FakeSource::new(pcm).with_block_size(1600).with_interval(Duration::from_millis(1)).with_hold_open(true),
        )
    }));
    rec.system_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        Arc::new(FakeSource::new(signal(1000)).with_block_size(1600).with_interval(Duration::from_millis(1)))
    }));
    rec.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));
    rec.create_chat = Some(Arc::new(|_| Ok("chat".into())));

    let progress = Arc::new(Mutex::new(Vec::<f64>::new()));
    let p2 = Arc::clone(&progress);
    rec.emit = Some(Arc::new(move |ev| {
        if let RecorderEvent::Progress { progress, .. } = ev {
            p2.lock().unwrap().push(progress);
        }
    }));

    let svc = DictaphoneService::new(DictaphoneConfig {
        recorder: rec,
        transcriber: Some(Arc::new(FakeBatch::new("Розмова про зустріч"))),
    });
    let m = svc.start(StartOptions { system_audio: true, ..Default::default() }).unwrap();
    wait_until(|| svc.state().elapsed_ms >= 3000);
    let stopped = svc.stop().unwrap();
    assert_eq!(stopped.status, Status::Transcribing);

    wait_until(|| svc.get(&m.id).is_ok_and(|(meta, _)| matches!(meta.status, Status::Done | Status::Failed)));
    let (final_meta, segs) = svc.get(&m.id).unwrap();
    assert_eq!(final_meta.status, Status::Done);
    assert!((final_meta.progress - 1.0).abs() < 1e-9);
    assert_eq!(final_meta.chat_session_id, "chat");
    assert!(!segs.is_empty());

    let prog = progress.lock().unwrap();
    assert!(!prog.is_empty());
    for w in prog.windows(2) {
        assert!(w[1] >= w[0] && w[1] <= 1.0);
    }
}

#[test]
fn recover_transcribing_and_missing_model() {
    for missing in [false, true] {
        let tmp = TempDirGuard::new(if missing { "recover_missing" } else { "recover_ok" });
        let id = "20261113-120000-ab12";
        let rec_dir = tmp.path().join(id);
        fs::create_dir_all(&rec_dir).unwrap();
        let mut pcm = vec![0_i16; 16_000];
        pcm.extend(signal(1200));
        write_mono_wav(&rec_dir, "mic.wav", &pcm);

        let meta = Meta {
            id: id.into(),
            status: Status::Transcribing,
            tracks: vec![Track { id: "mic".into(), file: "mic.wav".into(), available: true, ..Default::default() }],
            ..Default::default()
        };
        fs::write(rec_dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();

        let svc = DictaphoneService::new(DictaphoneConfig {
            recorder: RecorderConfig::new(tmp.path()),
            transcriber: if missing { None } else { Some(Arc::new(FakeBatch::new("Готово"))) },
        });
        svc.recover().unwrap();

        let want = if missing { Status::Failed } else { Status::Done };
        wait_until(|| svc.get(id).is_ok_and(|(m, _)| m.status == want));
        let (got, _) = svc.get(id).unwrap();
        if missing {
            assert!(!got.error.is_empty());
        }
        svc.close();
    }
}

#[test]
fn live_draft_writes_live_jsonl_and_emits_segment_events() {
    let tmp = TempDirGuard::new("live_happy");
    let seg_events = Arc::new(Mutex::new(Vec::<Segment>::new()));
    let sink = Arc::clone(&seg_events);

    let mut rec = RecorderConfig::new(tmp.path());
    rec.live = true;
    rec.emit = Some(Arc::new(move |ev| {
        if let RecorderEvent::Segment { segment, .. } = ev {
            sink.lock().unwrap().push(segment);
        }
    }));
    rec.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        let mut pcm = vec![0_i16; 16_000];
        pcm.extend(signal(1200));
        pcm.extend(vec![0_i16; 16_000]);
        Arc::new(FakeSource::new(pcm).with_block_size(1600).with_interval(Duration::ZERO).with_hold_open(true))
    }));
    rec.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));

    let svc = DictaphoneService::new(DictaphoneConfig {
        recorder: rec,
        transcriber: Some(Arc::new(FakeBatch::new("Чернетка фрази"))),
    });
    let m = svc.start(StartOptions::default()).unwrap();
    wait_until(|| !seg_events.lock().unwrap().is_empty());
    assert!(!svc.state().last_lines.is_empty());
    assert!(tmp.path().join(&m.id).join("live.jsonl").exists());

    let _ = svc.stop();
    wait_until(|| svc.get(&m.id).is_ok_and(|(meta, _)| meta.status == Status::Done));
}

#[test]
fn live_draft_segments_and_slow_machine_degradation() {
    let tmp = TempDirGuard::new("live_draft");
    let now_clock = Arc::new(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
    let clock_ref = Arc::clone(&now_clock);

    struct SlowBatch {
        clock: Arc<Mutex<SystemTime>>,
        called: AtomicUsize,
    }
    impl BatchTranscriber for SlowBatch {
        fn transcribe_files(&self, wavs: &[PathBuf], _cancel: &CancelToken) -> Result<Vec<String>, SttError> {
            if self.called.fetch_add(1, Ordering::Relaxed) == 0 {
                std::thread::sleep(Duration::from_millis(50));
                *self.clock.lock().unwrap() += Duration::from_secs(65);
            }
            Ok(vec!["Чернетка".into(); wavs.len()])
        }
    }

    let events = Arc::new(Mutex::new(Vec::<RecorderEvent>::new()));
    let ev_sink = Arc::clone(&events);
    let mut rec = RecorderConfig::new(tmp.path());
    rec.live = true;
    rec.now = Some(Arc::new(move || *clock_ref.lock().unwrap()));
    rec.emit = Some(Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)));
    rec.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        let mut pcm = Vec::new();
        for _ in 0..10 {
            pcm.extend(vec![0_i16; 16_000]);
            pcm.extend(signal(1200));
        }
        pcm.extend(vec![0_i16; 16_000]);
        Arc::new(FakeSource::new(pcm).with_block_size(1600).with_interval(Duration::ZERO).with_hold_open(true))
    }));
    rec.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));

    let svc = DictaphoneService::new(DictaphoneConfig {
        recorder: rec,
        transcriber: Some(Arc::new(SlowBatch { clock: Arc::clone(&now_clock), called: AtomicUsize::new(0) })),
    });
    let m = svc.start(StartOptions::default()).unwrap();
    wait_until(|| svc.state().live_lagging);
    assert!(svc.state().live_lagging);
    let _ = svc.stop();
    wait_until(|| svc.get(&m.id).is_ok_and(|(meta, _)| matches!(meta.status, Status::Done | Status::Failed)));
}

#[test]
fn live_queue_overflow_sets_lagging() {
    let hub = LiveHub::default();
    for i in 0..=LIVE_QUEUE_CAP {
        let overflow = hub.push_item(LiveItem {
            track: "mic".into(),
            chunk: crate::recorder::SpeechChunk { start_ms: (i as i64) * 100, pcm: signal(500), speech_ms: 500 },
            queued: Timestamp::now(),
        });
        assert_eq!(overflow, i == LIVE_QUEUE_CAP);
    }
    let (lag, _) = hub.snapshot();
    assert!(lag);
    assert!(hub.queue_state.lock().unwrap().queue.is_empty());
}

#[test]
fn scan_wav_and_recognize_items_clean_temp_files() {
    let tmp = TempDirGuard::new("scan_recognize");
    let mut pcm = vec![0_i16; 16_000];
    pcm.extend(signal(1000));
    pcm.extend(vec![0_i16; 16_000]);
    write_mono_wav(tmp.path(), "mic.wav", &pcm);

    let mut chunks = Vec::new();
    scan_wav(&tmp.path().join("mic.wav"), &mut |c| {
        chunks.push(c);
        Ok(())
    })
    .unwrap();
    assert_eq!(chunks.len(), 1);

    let items = vec![LiveItem { track: "mic".into(), chunk: chunks.remove(0), queued: Timestamp::now() }];
    let segs = recognize_items(tmp.path(), &items, &FakeBatch::new("Тест"), "test", &CancelToken::new()).unwrap();
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].text, "Тест");
    assert!(!tmp.path().join("tmp").join("test-00.wav").exists());
}

#[test]
fn library_imports_legacy_recordings_and_lists_entries() {
    let src = TempDirGuard::new("legacy_src");
    let dst = TempDirGuard::new("legacy_dst");
    let id = "20261113-221929-2727";
    let old_rec = src.path().join(id);
    fs::create_dir_all(&old_rec).unwrap();

    let meta_json = r#"{
        "id": "20261113-221929-2727",
        "title": "Старий запис",
        "started_at": "2026-11-13T22:19:29+02:00",
        "duration_ms": 65000,
        "status": "done",
        "tracks": [
            {"id": "mic", "label": "Я", "file": "mic.wav", "available": true},
            {"id": "system", "label": "Співрозмовник", "file": "system.wav", "available": true}
        ]
    }"#;
    fs::write(old_rec.join("meta.json"), meta_json).unwrap();
    fs::write(old_rec.join("transcript.json"), r#"[{"track":"mic","start_ms":0,"end_ms":1000,"text":"Привіт"}]"#)
        .unwrap();
    write_mono_wav(&old_rec, "mic.wav", &[100, 200, 300]);
    fs::create_dir_all(src.path().join("not-an-id")).unwrap();

    let svc = DictaphoneService::new(DictaphoneConfig::new(dst.path()));
    let rep = import_recordings(src.path(), dst.path()).unwrap();
    assert_eq!(rep.imported, vec![id]);
    assert_eq!(rep.skipped_invalid, vec!["not-an-id"]);

    let rep2 = svc.import_from(src.path()).unwrap();
    assert!(rep2.imported.is_empty());
    assert_eq!(rep2.skipped_existing, vec![id]);

    let entries = svc.list_entries().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].meta.title, "Старий запис");
    assert_eq!(entries[0].duration_display, "01:05");
    assert_eq!(entries[0].segment_count, 1);
    assert!(entries[0].has_audio);
    assert_eq!(format_duration_ms(3_661_000), "01:01:01");

    svc.rename(id, "Оновлена назва").unwrap();
    svc.rename_speaker(id, "system", "Олег").unwrap();
    let (updated, _) = svc.get(id).unwrap();
    assert_eq!(updated.title, "Оновлена назва");
    assert_eq!(updated.tracks[1].label, "Олег");

    svc.delete_audio(id).unwrap();
    let entries_after = svc.list_entries().unwrap();
    assert!(!entries_after[0].has_audio);
    let _ = summarize_recording(&updated, &[]);
    svc.delete(id).unwrap();
    assert!(svc.list().unwrap().is_empty());
}

struct FakeBackend {
    plays: Mutex<Vec<StereoTrackSource>>,
    stops: AtomicUsize,
}

impl FakeBackend {
    fn new() -> Self {
        Self { plays: Mutex::new(Vec::new()), stops: AtomicUsize::new(0) }
    }
}

impl PlaybackBackend for FakeBackend {
    fn play_stereo(&self, source: StereoTrackSource) {
        self.plays.lock().unwrap().push(source);
    }

    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn stereo_player_left_mic_right_other_seek_pause_and_mute() {
    let tmp = TempDirGuard::new("player");
    let id = "20261113-120000-ab12";
    let dir = tmp.path().join(id);
    fs::create_dir_all(&dir).unwrap();
    write_mono_wav(&dir, "mic.wav", &vec![1000_i16; 16_000]);
    write_mono_wav(&dir, "system.wav", &vec![2000_i16; 8_000]);

    let backend = Arc::new(FakeBackend::new());
    let player = DictaphonePlayer::new(backend.clone());
    let loaded = player.load(tmp.path(), id).unwrap();
    assert_eq!(loaded.duration_ms, 1000);
    assert_eq!(loaded.status, PlayerStatus::Stopped);

    let playing = player.play().unwrap();
    assert_eq!(playing.status, PlayerStatus::Playing);
    let gen = player.generation();

    let mut out = [0_i16; 8];
    {
        let mut plays = backend.plays.lock().unwrap();
        let src = plays.last_mut().unwrap();
        assert_eq!(src.fill_interleaved(&mut out), 4);
        assert!(out[0] > 0 && out[1] > 0);
    }

    let paused = player.pause();
    assert_eq!(paused.status, PlayerStatus::Paused);

    player.set_mute(ChannelMute { left_mic: true, right_other: false });
    // Inside system.wav (500 ms long); past its end the right channel is silence by design.
    player.seek_ms(250).unwrap();
    player.play().unwrap();
    {
        let mut plays = backend.plays.lock().unwrap();
        let src = plays.last_mut().unwrap();
        assert_eq!(src.fill_interleaved(&mut out), 4);
        assert_eq!(out[0], 0, "left mic channel should be muted");
        assert!(out[1] > 0, "right other channel should still play");
    }

    player.handle_event(gen, PlaybackEvent::Finished);
    assert_eq!(player.state().status, PlayerStatus::Playing, "stale generation ignored");
    player.handle_event(player.generation(), PlaybackEvent::Finished);
    assert_eq!(player.state().status, PlayerStatus::Stopped);
}

#[test]
fn default_title_uses_local_time_offset() {
    let tmp = TempDirGuard::new("local_title");
    let mut rec = RecorderConfig::new(tmp.path());
    rec.mic_factory =
        Some(Arc::new(|| -> Arc<dyn CaptureSource> { Arc::new(FakeSource::new(signal(200)).with_hold_open(true)) }));
    rec.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));
    rec.now = Some(Arc::new(|| SystemTime::from(Timestamp::parse_rfc3339("2026-12-26T22:45:00Z").unwrap())));
    rec.local_offset_secs = Some(7200);

    let svc = DictaphoneService::new(DictaphoneConfig { recorder: rec, transcriber: None });
    let manual = svc.start(StartOptions::default()).unwrap();
    assert_eq!(manual.title, "Conversation 27.12 00:45");
    let _ = svc.stop();

    let mut rec2 = RecorderConfig::new(tmp.path());
    rec2.mic_factory =
        Some(Arc::new(|| -> Arc<dyn CaptureSource> { Arc::new(FakeSource::new(signal(200)).with_hold_open(true)) }));
    rec2.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));
    rec2.now = Some(Arc::new(|| SystemTime::from(Timestamp::parse_rfc3339("2026-12-26T02:15:00Z").unwrap())));
    rec2.local_offset_secs = Some(-18_000);

    let svc2 = DictaphoneService::new(DictaphoneConfig { recorder: rec2, transcriber: None });
    let call = svc2.start(StartOptions { call_app: "Zoom".into(), ..Default::default() }).unwrap();
    assert_eq!(call.title, "Call Zoom 25.12 21:15");
    let _ = svc2.stop();
}

#[test]
fn rename_persists_across_reopen_and_import_preserves_old_files() {
    let src = TempDirGuard::new("import_src");
    let dst = TempDirGuard::new("import_dst");
    let id = "20261226-153000-aa11";
    let old_rec = src.path().join(id);
    fs::create_dir_all(&old_rec).unwrap();

    let meta_bytes = serde_json::to_vec(&Meta {
        id: id.into(),
        title: "Original".into(),
        status: Status::Done,
        tracks: vec![
            Track {
                id: "mic".into(),
                label: "Me".into(),
                file: "mic.wav".into(),
                available: true,
                ..Default::default()
            },
            Track {
                id: "system".into(),
                label: "Other side".into(),
                file: "system.wav".into(),
                available: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .unwrap();
    fs::write(old_rec.join("meta.json"), &meta_bytes).unwrap();
    write_mono_wav(&old_rec, "mic.wav", &[10, 20, 30]);
    let wav_before = fs::read(old_rec.join("mic.wav")).unwrap();

    let svc = DictaphoneService::new(DictaphoneConfig::new(dst.path()));
    let rep = svc.import_from(src.path()).unwrap();
    assert_eq!(rep.imported, vec![id]);
    assert_eq!(fs::read(old_rec.join("meta.json")).unwrap(), meta_bytes);
    assert_eq!(fs::read(old_rec.join("mic.wav")).unwrap(), wav_before);

    svc.rename(id, "Renamed Call").unwrap();
    svc.rename_speaker(id, "mic", "Iryna").unwrap();
    svc.rename_speaker(id, "system", "Taras").unwrap();
    drop(svc);

    let reopened = DictaphoneService::new(DictaphoneConfig::new(dst.path()));
    let (meta, _) = reopened.get(id).unwrap();
    assert_eq!(meta.title, "Renamed Call");
    assert_eq!(meta.tracks[0].label, "Iryna");
    assert_eq!(meta.tracks[1].label, "Taras");
    assert_eq!(fs::read(old_rec.join("meta.json")).unwrap(), meta_bytes);
}

#[test]
fn live_draft_updates_and_is_replaced_by_final_transcript() {
    struct SplitBatch;
    impl BatchTranscriber for SplitBatch {
        fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError> {
            if cancel.is_cancelled() {
                return Err(SttError::Cancelled);
            }
            let reply = if wavs
                .first()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("live-"))
            {
                "Чернетка"
            } else {
                "Фінальний чистий текст"
            };
            Ok(vec![reply.into(); wavs.len()])
        }
    }

    let tmp = TempDirGuard::new("draft_to_final");
    let mut rec = RecorderConfig::new(tmp.path());
    rec.live = true;
    rec.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));
    rec.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        let mut pcm = vec![0_i16; 16_000];
        pcm.extend(signal(1200));
        pcm.extend(vec![0_i16; 16_000]);
        Arc::new(
            FakeSource::new(pcm).with_block_size(1600).with_interval(Duration::from_millis(2)).with_hold_open(true),
        )
    }));

    let svc = DictaphoneService::new(DictaphoneConfig { recorder: rec, transcriber: Some(Arc::new(SplitBatch)) });
    let meta = svc.start(StartOptions::default()).unwrap();
    wait_until(|| !svc.state().last_lines.is_empty());
    let (_, draft_segs) = svc.get(&meta.id).unwrap();
    assert_eq!(draft_segs.last().map(|s| s.text.as_str()), Some("Чернетка"));

    svc.stop().unwrap();
    wait_until(|| svc.get(&meta.id).is_ok_and(|(m, _)| m.status == Status::Done));
    let (_, final_segs) = svc.get(&meta.id).unwrap();
    assert_eq!(final_segs.len(), 1);
    assert_eq!(final_segs[0].text, "Фінальний чистий текст");
}

#[test]
fn set_mic_device_updates_shared_slot_for_next_recording() {
    let tmp = TempDirGuard::new("mic_slot");
    let slot = Arc::new(Mutex::new(Some("mic-a".to_string())));
    let mut cfg = RecorderConfig::new(tmp.path());
    cfg.mic_device_slot = Some(Arc::clone(&slot));
    let svc = DictaphoneService::new(DictaphoneConfig { recorder: cfg, transcriber: None });
    svc.set_mic_device(Some("mic-b".into()));
    assert_eq!(slot.lock().unwrap().as_deref(), Some("mic-b"));
    svc.set_mic_device(None);
    assert_eq!(*slot.lock().unwrap(), None);
}

#[test]
fn list_recent_orders_newest_first_and_limits_without_wavs() {
    let tmp = TempDirGuard::new("list_recent");
    let entries = [
        ("20260101-100000-0001", "First call", 1_700_000_010_i64, 15_000_i64, Status::Done),
        ("20260102-100000-0002", "Second call", 1_700_000_020_i64, 25_000_i64, Status::Interrupted),
        ("20260103-100000-0003", "Third call", 1_700_000_030_i64, 35_000_i64, Status::Failed),
        ("20260104-100000-0004", "Fourth call", 1_700_000_040_i64, 45_000_i64, Status::Transcribing),
    ];
    for (id, title, ts, dur, status) in entries {
        let dir = tmp.path().join(id);
        fs::create_dir_all(&dir).unwrap();
        let meta = Meta {
            id: id.into(),
            title: title.into(),
            started_at: Timestamp::from_unix(ts, 0),
            duration_ms: dur,
            status,
            ..Default::default()
        };
        fs::write(dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
    }
    fs::create_dir_all(tmp.path().join("not-an-id")).unwrap();
    fs::write(tmp.path().join("20260105-100000-0005.tmp"), b"ignored").unwrap();

    let svc = DictaphoneService::new(DictaphoneConfig::new(tmp.path()));
    let recent = svc.list_recent(3).unwrap();
    assert_eq!(recent.len(), 3);
    assert_eq!(recent[0].id, "20260104-100000-0004");
    assert_eq!(recent[0].title, "Fourth call");
    assert_eq!(recent[0].duration_ms, 45_000);
    assert_eq!(recent[0].status, Status::Transcribing);
    assert_eq!(recent[1].id, "20260103-100000-0003");
    assert_eq!(recent[2].id, "20260102-100000-0002");
}

#[test]
fn microphone_only_never_opens_the_pc_channel() {
    let tmp = TempDirGuard::new("mic_only");
    let mut rec = RecorderConfig::new(tmp.path());
    rec.mic_factory = Some(Arc::new(|| -> Arc<dyn CaptureSource> {
        Arc::new(FakeSource::new(signal(1000)).with_block_size(1600).with_hold_open(true))
    }));
    let opened = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&opened);
    rec.system_factory = Some(Arc::new(move || -> Arc<dyn CaptureSource> {
        count.fetch_add(1, Ordering::SeqCst);
        Arc::new(FakeSource::new(signal(1000)))
    }));
    rec.free_bytes = Some(Arc::new(|_| Ok(2_u64 << 30)));
    let svc = DictaphoneService::new(DictaphoneConfig { recorder: rec, transcriber: None });
    let m = svc.start(StartOptions { system_audio: false, ..Default::default() }).unwrap();
    svc.stop().unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 0);
    let (meta, _) = svc.get(&m.id).unwrap();
    assert!(meta.tracks.iter().any(|t| t.id == "system" && !t.available));
    assert!(!tmp.path().join(&m.id).join("system.wav").exists());
}
