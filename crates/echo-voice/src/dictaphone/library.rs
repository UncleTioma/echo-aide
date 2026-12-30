use std::fs;
use std::io;
use std::path::Path;

use crate::recorder::{is_valid_id, read_file_retry, Meta, RecorderError, Segment, Status};

const IMPORTABLE_FILES: [&str; 8] = [
    "meta.json",
    "transcript.json",
    "live.jsonl",
    "notes.md",
    "notes.meta.json",
    "playback.json",
    "mic.wav",
    "system.wav",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentRecording {
    pub id: String,
    pub title: String,
    pub duration_ms: i64,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordingEntry {
    pub meta: Meta,
    pub has_audio: bool,
    pub mic_available: bool,
    pub system_available: bool,
    pub duration_display: String,
    pub segment_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: Vec<String>,
    pub skipped_existing: Vec<String>,
    pub skipped_invalid: Vec<String>,
}

pub fn format_duration_ms(duration_ms: i64) -> String {
    let total_secs = duration_ms.max(0) / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs / 60) % 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

pub fn summarize_recording(meta: &Meta, segments: &[Segment]) -> RecordingEntry {
    let mic_available = meta.tracks.iter().any(|t| t.id == "mic" && t.available);
    let system_available = meta.tracks.iter().any(|t| t.id == "system" && t.available);
    RecordingEntry {
        meta: meta.clone(),
        has_audio: !meta.audio_deleted && meta.audio_bytes > 0,
        mic_available,
        system_available,
        duration_display: format_duration_ms(meta.duration_ms),
        segment_count: segments.len(),
    }
}

/// Reads only `meta.json` per valid recording folder so recent lists never scan audio or transcripts.
pub fn list_recent_recordings(dir: &Path, limit: usize) -> Result<Vec<RecentRecording>, RecorderError> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(RecorderError::Io(e)),
    };
    let mut metas = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(id) = name.to_str() else {
            continue;
        };
        if !is_valid_id(id) {
            continue;
        }
        let Ok(bytes) = read_file_retry(&entry.path().join("meta.json")) else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<Meta>(&bytes) else {
            continue;
        };
        metas.push(meta);
    }
    metas.sort_by_key(|m| std::cmp::Reverse(m.started_at));
    if limit > 0 && metas.len() > limit {
        metas.truncate(limit);
    }
    Ok(metas
        .into_iter()
        .map(|m| RecentRecording {
            id: m.id,
            title: m.title,
            duration_ms: m.duration_ms,
            status: m.status,
        })
        .collect())
}

pub fn import_recordings(from_dir: &Path, to_dir: &Path) -> Result<ImportReport, RecorderError> {
    let mut report = ImportReport::default();
    let entries = match fs::read_dir(from_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(report),
        Err(e) => return Err(RecorderError::Io(e)),
    };
    fs::create_dir_all(to_dir)?;

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(id) = name.to_str() else {
            continue;
        };
        if !is_valid_id(id) {
            report.skipped_invalid.push(id.to_string());
            continue;
        }

        let src_dir = entry.path();
        let meta_path = src_dir.join("meta.json");
        let Ok(meta_bytes) = read_file_retry(&meta_path) else {
            report.skipped_invalid.push(id.to_string());
            continue;
        };
        if serde_json::from_slice::<Meta>(&meta_bytes).is_err() {
            report.skipped_invalid.push(id.to_string());
            continue;
        }

        let dst_dir = to_dir.join(id);
        if dst_dir.exists() {
            report.skipped_existing.push(id.to_string());
            continue;
        }

        let stage_dir = to_dir.join(format!("{id}.importing"));
        let _ = fs::remove_dir_all(&stage_dir);
        fs::create_dir_all(&stage_dir)?;
        for file_name in IMPORTABLE_FILES {
            let src_file = src_dir.join(file_name);
            if src_file.is_file() {
                if let Err(err) = fs::copy(&src_file, stage_dir.join(file_name)) {
                    let _ = fs::remove_dir_all(&stage_dir);
                    return Err(RecorderError::Io(err));
                }
            }
        }
        if let Err(err) = fs::rename(&stage_dir, &dst_dir) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(RecorderError::Io(err));
        }
        report.imported.push(id.to_string());
    }

    report.imported.sort();
    report.skipped_existing.sort();
    report.skipped_invalid.sort();
    Ok(report)
}
