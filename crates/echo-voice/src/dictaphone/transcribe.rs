use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use echo_core::i18n::{tr, tr_args};

use crate::recorder::{
    is_valid_id, normalize_segment, write_json_atomic, EmitFn, LiveItem, Meta, NotifyFn, RecorderError, RecorderEvent,
    RecorderService, Segment, Segmenter, SpeechChunk, Status, Timestamp, UpdateChatFn, FRAME_SAMPLES, SAMPLE_RATE,
};
use crate::sanitizer::is_hallucination;
use crate::stt::batch::append_txt_extension;
use crate::stt::{BatchTranscriber, CancelToken, SttError};
use crate::wav::WavWriter;

const FINAL_BATCH_MAX: usize = 16;

#[derive(Debug)]
pub enum TranscribeError {
    Recorder(RecorderError),
    Stt(SttError),
    Io(io::Error),
    Message(String),
}

impl fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Recorder(e) => e.fmt(f),
            Self::Stt(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::Message(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for TranscribeError {}

impl From<RecorderError> for TranscribeError {
    fn from(e: RecorderError) -> Self {
        Self::Recorder(e)
    }
}

impl From<SttError> for TranscribeError {
    fn from(e: SttError) -> Self {
        Self::Stt(e)
    }
}

impl From<io::Error> for TranscribeError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn normalized_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphabetic() || ch.is_numeric() {
            cur.extend(ch.to_lowercase());
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Drops `mic` segments whose words overlap >= 50% (Jaccard) with an overlapping `system` segment.
pub fn deduplicate_echo(segments: &[Segment]) -> Vec<Segment> {
    let mut sorted = segments.to_vec();
    sorted.sort_by_key(|s| s.start_ms);
    let mut out = Vec::with_capacity(sorted.len());
    for seg in &sorted {
        let mut duplicate = false;
        if seg.track == "mic" {
            let words: HashSet<String> = normalized_words(&seg.text).into_iter().collect();
            for other in &sorted {
                if other.track != "system" || other.end_ms <= seg.start_ms || other.start_ms >= seg.end_ms {
                    continue;
                }
                let mut union = words.clone();
                let mut seen = HashSet::new();
                let mut intersection = 0_usize;
                for w in normalized_words(&other.text) {
                    if words.contains(&w) && seen.insert(w.clone()) {
                        intersection += 1;
                    }
                    union.insert(w);
                }
                if !union.is_empty() && (intersection as f64) / (union.len() as f64) >= 0.5 {
                    duplicate = true;
                    break;
                }
            }
        }
        if !duplicate {
            out.push(seg.clone());
        }
    }
    out
}

/// Orders segments chronologically, deduplicates mic echo, and merges consecutive
/// same-track utterances separated by less than two seconds.
pub fn merge_segments_by_time(segments: &[Segment]) -> Vec<Segment> {
    let deduped = deduplicate_echo(segments);
    let mut merged: Vec<Segment> = Vec::with_capacity(deduped.len());
    for seg in deduped {
        if let Some(last) = merged.last_mut() {
            if last.track == seg.track && seg.start_ms.saturating_sub(last.end_ms) < 2000 {
                if !last.text.is_empty() && !seg.text.is_empty() {
                    last.text.push(' ');
                }
                last.text.push_str(&seg.text);
                last.end_ms = last.end_ms.max(seg.end_ms);
                continue;
            }
        }
        merged.push(seg);
    }
    merged
}

/// Reads a mono PCM16 WAV in bounded blocks so two-hour tracks need minimal RAM.
pub fn scan_wav(
    path: &Path,
    consume: &mut dyn FnMut(SpeechChunk) -> Result<(), TranscribeError>,
) -> Result<(), TranscribeError> {
    let mut file = fs::File::open(path)?;
    let mut header = [0_u8; 12];
    file.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return Err(TranscribeError::Message(tr("Invalid WAV file").into()));
    }

    loop {
        let mut h = [0_u8; 8];
        file.read_exact(&mut h)?;
        let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
        if &h[..4] == b"data" {
            let mut segmenter = Segmenter::new(true);
            let mut remaining = u64::from(size);
            let mut buf = vec![0_u8; FRAME_SAMPLES * 2 * 10];
            let mut carry: Option<u8> = None;

            while remaining > 0 {
                let to_read = remaining.min(buf.len() as u64) as usize;
                let n = match file.read(&mut buf[..to_read]) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.into()),
                };
                remaining -= n as u64;

                let mut pcm = Vec::with_capacity((n + usize::from(carry.is_some())) / 2);
                let slice = &buf[..n];
                let body = if let Some(prev) = carry.take() {
                    if let Some((&first, rest)) = slice.split_first() {
                        pcm.push(i16::from_le_bytes([prev, first]));
                        rest
                    } else {
                        carry = Some(prev);
                        &[]
                    }
                } else {
                    slice
                };
                let (pairs, rem) = body.as_chunks::<2>();
                for pair in pairs {
                    pcm.push(i16::from_le_bytes(*pair));
                }
                if let Some(&odd) = rem.first() {
                    carry = Some(odd);
                }

                if !pcm.is_empty() {
                    for chunk in segmenter.push(&pcm) {
                        consume(chunk)?;
                    }
                }
            }
            for chunk in segmenter.flush() {
                consume(chunk)?;
            }
            return Ok(());
        }
        let skip = i64::from(size) + i64::from(size & 1);
        file.seek(SeekFrom::Current(skip))?;
    }
}

struct TempBatchFiles(Vec<PathBuf>);

impl Drop for TempBatchFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
            let _ = fs::remove_file(append_txt_extension(path));
        }
    }
}

pub fn recognize_items(
    dir: &Path,
    items: &[LiveItem],
    stt: &dyn BatchTranscriber,
    prefix: &str,
    cancel: &CancelToken,
) -> Result<Vec<Segment>, TranscribeError> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let tmp_dir = dir.join("tmp");
    fs::create_dir_all(&tmp_dir)?;
    let mut guard = TempBatchFiles(Vec::with_capacity(items.len()));

    for (i, item) in items.iter().enumerate() {
        let wav_path = tmp_dir.join(format!("{prefix}-{i:02}.wav"));
        let mut writer = WavWriter::create(&wav_path, SAMPLE_RATE, 1)?;
        guard.0.push(wav_path);
        writer.write(&normalize_segment(&item.chunk.pcm))?;
        writer.close()?;
    }

    let texts = stt.transcribe_files(&guard.0, cancel)?;
    if texts.len() != items.len() {
        return Err(TranscribeError::Message(tr("Speech recognition engine returned an incomplete batch").into()));
    }

    let mut out = Vec::new();
    for (item, text) in items.iter().zip(texts) {
        let trimmed = text.trim();
        if trimmed.is_empty() || is_hallucination(trimmed, item.chunk.speech_ms) {
            continue;
        }
        let duration_ms = (item.chunk.pcm.len() as i64) * 1000 / i64::from(SAMPLE_RATE);
        out.push(Segment {
            track: item.track.clone(),
            start_ms: item.chunk.start_ms,
            end_ms: item.chunk.start_ms + duration_ms,
            text: trimmed.to_string(),
        });
    }
    Ok(out)
}

struct RemoveDirOnDrop(PathBuf);

impl Drop for RemoveDirOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Default)]
pub struct TranscribeCallbacks {
    pub emit: Option<EmitFn>,
    pub update_chat: Option<UpdateChatFn>,
    pub notify: Option<NotifyFn>,
}

pub fn transcribe_recording(
    svc: &RecorderService,
    base_dir: &Path,
    id: &str,
    stt: Option<&dyn BatchTranscriber>,
    cancel: &CancelToken,
    callbacks: &TranscribeCallbacks,
) -> Result<(Meta, Vec<Segment>), TranscribeError> {
    let Some(stt) = stt else {
        return Err(TranscribeError::Message(tr("Local speech recognition model is not installed").into()));
    };
    if !is_valid_id(id) {
        return Err(TranscribeError::Recorder(RecorderError::Message(tr("Invalid recording ID").into())));
    }
    let (meta, _) = svc.get(id)?;
    let rec_dir = base_dir.join(id);
    let tmp_dir = rec_dir.join("tmp");
    fs::create_dir_all(&tmp_dir)?;
    let _tmp_cleanup = RemoveDirOnDrop(tmp_dir);

    let mut total = 0_usize;
    for track in &meta.tracks {
        if !is_safe_track_file(&track.file) {
            continue;
        }
        let track_path = rec_dir.join(&track.file);
        if !track_path.exists() {
            continue;
        }
        scan_wav(&track_path, &mut |_| {
            if cancel.is_cancelled() {
                return Err(TranscribeError::Stt(SttError::Cancelled));
            }
            total += 1;
            Ok(())
        })?;
    }

    let mut state = FinalBatchState {
        svc,
        rec_dir: &rec_dir,
        id,
        stt,
        cancel,
        emit: callbacks.emit.as_ref(),
        batch: Vec::new(),
        all: Vec::new(),
        completed: 0,
        total,
    };

    for track in &meta.tracks {
        if !is_safe_track_file(&track.file) {
            continue;
        }
        let track_path = rec_dir.join(&track.file);
        if !track_path.exists() {
            continue;
        }
        let track_id = track.id.clone();
        scan_wav(&track_path, &mut |chunk| {
            if cancel.is_cancelled() {
                return Err(TranscribeError::Stt(SttError::Cancelled));
            }
            state.batch.push(LiveItem { track: track_id.clone(), chunk, queued: Timestamp::now() });
            if state.batch.len() >= FINAL_BATCH_MAX {
                state.flush()?;
            }
            Ok(())
        })?;
    }
    state.flush()?;

    let deduped = deduplicate_echo(&state.all);
    write_json_atomic(&rec_dir.join("transcript.json"), &deduped)?;
    let done_meta = svc.mutate(id, |m| {
        m.progress = 1.0;
        m.status = Status::Done;
        Ok(())
    })?;
    if let Some(cb) = &callbacks.update_chat {
        cb(&done_meta, &deduped);
    }
    if let Some(cb) = &callbacks.emit {
        cb(RecorderEvent::Done(Box::new(done_meta.clone())));
    }
    if let Some(cb) = &callbacks.notify {
        cb(&tr_args(echo_core::recordings::TRANSCRIBED, &[("title", &done_meta.title)]));
    }
    Ok((done_meta, deduped))
}

struct FinalBatchState<'a> {
    svc: &'a RecorderService,
    rec_dir: &'a Path,
    id: &'a str,
    stt: &'a dyn BatchTranscriber,
    cancel: &'a CancelToken,
    emit: Option<&'a EmitFn>,
    batch: Vec<LiveItem>,
    all: Vec<Segment>,
    completed: usize,
    total: usize,
}

impl FinalBatchState<'_> {
    fn flush(&mut self) -> Result<(), TranscribeError> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let segs = recognize_items(self.rec_dir, &self.batch, self.stt, "final", self.cancel)?;
        self.all.extend(segs);
        self.completed += self.batch.len();
        self.batch.clear();
        let progress = if self.total == 0 { 1.0 } else { (self.completed as f64) / (self.total as f64) };
        let updated = self.svc.mutate(self.id, |m| {
            m.progress = progress;
            Ok(())
        })?;
        if let Some(cb) = self.emit {
            cb(RecorderEvent::Progress { id: self.id.to_string(), progress: updated.progress });
        }
        Ok(())
    }
}

fn is_safe_track_file(file: &str) -> bool {
    !file.is_empty()
        && !file.contains('/')
        && !file.contains('\\')
        && Path::new(file).file_name().and_then(|s| s.to_str()) == Some(file)
}
