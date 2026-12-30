use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use echo_core::i18n::Language;
use echo_core::privacy::Engine as PrivacyEngine;

use crate::http::CancelToken;

use super::{
    build_recording_prompt, build_recording_prompt_for_lang, condense, format_transcript, format_transcript_for_lang,
    prepare_recording_prompt, recording_task, recording_task_for_lang, split_utterances, transcript_limit,
    PrivacySummaryGenerator, RecordingPromptRequest, SummaryError, SummaryGenerator, TranscriptMeta, TranscriptSegment,
    TranscriptTrack,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("echo_summary_{}_{}_{}", std::process::id(), seq, label));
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

struct FnGenerator<F>(F, AtomicUsize);

impl<F> FnGenerator<F>
where
    F: Fn(usize, &str) -> Result<String, SummaryError> + Send + Sync,
{
    fn new(f: F) -> Self {
        Self(f, AtomicUsize::new(0))
    }
}

impl<F> FnGenerator<F> {
    fn calls(&self) -> usize {
        self.1.load(Ordering::Relaxed)
    }
}

impl<F> SummaryGenerator for FnGenerator<F>
where
    F: Fn(usize, &str) -> Result<String, SummaryError> + Send + Sync,
{
    fn generate(&self, prompt: &str, _cancel: &CancelToken) -> Result<String, SummaryError> {
        let idx = self.1.fetch_add(1, Ordering::Relaxed) + 1;
        (self.0)(idx, prompt)
    }
}

#[test]
fn condense_cache_and_invalidation() {
    let dir = TempDirGuard::new("cache");
    let cancel = CancelToken::new();
    let line = format!("[00:00:00] Я: {}\n", "а".repeat(900));
    let text = line.repeat(20);
    let generator = FnGenerator::new(|_: usize, prompt: &str| {
        assert!(prompt.contains("[00:00:00] Я:"), "lost utterance");
        Ok("Факт".into())
    });

    let first = condense(dir.path(), &text, "ollama", Some(&generator), &cancel).unwrap();
    assert!(first.condensed);
    assert!(!first.text.is_empty());

    let before = generator.calls();
    condense(dir.path(), &text, "ollama", Some(&generator), &cancel).unwrap();
    assert_eq!(generator.calls(), before, "cache should avoid model call");

    let changed = format!("{text}Зміна");
    condense(dir.path(), &changed, "ollama", Some(&generator), &cancel).unwrap();
    assert!(generator.calls() > before, "hash not invalidated");

    let before = generator.calls();
    condense(dir.path(), &changed, "lmstudio", Some(&generator), &cancel).unwrap();
    assert!(generator.calls() > before, "provider not invalidated");
}

#[test]
fn condense_boundaries_failure_and_no_partial_cache() {
    let chunks = split_utterances("1234\n5678\n90", 9).unwrap();
    assert_eq!(chunks.join("\n"), "1234\n5678\n90");
    for chunk in &chunks {
        assert!(chunk.chars().count() <= 9);
    }

    let dir = TempDirGuard::new("fail");
    let cancel = CancelToken::new();
    let text = format!("{}\n", "я".repeat(1000)).repeat(20);
    let generator = FnGenerator::new(|call: usize, _: &str| {
        if call == 2 {
            return Err(SummaryError::Message("offline".into()));
        }
        Ok("Факт".into())
    });

    let err = condense(dir.path(), &text, "local", Some(&generator), &cancel).unwrap_err();
    assert!(!err.to_string().is_empty());
    assert!(!dir.path().join("notes.meta.json").exists(), "partial cache exists");
    assert!(!dir.path().join("notes.md").exists(), "partial notes exist");
}

#[test]
fn condense_does_not_silently_truncate() {
    let dir = TempDirGuard::new("oversized");
    let text = "а".repeat(13_000);
    let generator = FnGenerator::new(|_: usize, _: &str| panic!("oversized utterance sent"));
    assert!(condense(dir.path(), &text, "local", Some(&generator), &CancelToken::new()).is_err());
}

#[test]
fn condense_recursively_bounds_notes() {
    let dir = TempDirGuard::new("recursive");
    let text = format!("{}\n", "а".repeat(1000)).repeat(30);
    let generator =
        FnGenerator::new(
            |call: usize, _: &str| {
                if call <= 4 {
                    Ok("б".repeat(3500))
                } else {
                    Ok("Стислий факт".into())
                }
            },
        );

    let res = condense(dir.path(), &text, "local", Some(&generator), &CancelToken::new()).unwrap();
    assert!(res.condensed);
    assert!(res.text.chars().count() <= 9600);
    assert!(generator.calls() > 4);
}

#[test]
fn condense_rejects_non_shrinking_notes() {
    let dir = TempDirGuard::new("nonshrink");
    let text = format!("{}\n", "а".repeat(1000)).repeat(20);
    let generator = FnGenerator::new(|_: usize, _: &str| Ok("б".repeat(10_000)));
    assert!(condense(dir.path(), &text, "local", Some(&generator), &CancelToken::new()).is_err());
}

#[test]
fn recording_task_prompts() {
    for cmd in ["підсумок", "тз"] {
        let prompt = recording_task(cmd);
        assert!(prompt.contains("Не вигадуй"));
        assert!(prompt.contains("[не обговорювалось]"));
    }
    assert!(recording_task("тз").contains("10. Ризики"));
    assert_eq!(recording_task("Про що домовились?"), "Про що домовились?");

    assert!(recording_task_for_lang("summary", Language::En).contains("[not discussed]"));
    assert!(recording_task_for_lang("spec", Language::En).contains("10. Risks."));
    assert!(recording_task_for_lang("Create Summary!", Language::Uk).contains("Обов'язкові розділи"));
}

#[test]
fn format_and_build_recording_prompt_match_go() {
    let segs = vec![
        TranscriptSegment { track: "system".into(), start_ms: 100, end_ms: 1500, text: "Привіт".into() },
        TranscriptSegment { track: "system".into(), start_ms: 2500, end_ms: 4000, text: "як справи?".into() },
        TranscriptSegment { track: "mic".into(), start_ms: 5000, end_ms: 6000, text: "Добре".into() },
    ];
    let meta = TranscriptMeta {
        tracks: vec![TranscriptTrack { id: "system".into(), label: "Олена".into() }],
        is_draft: true,
    };
    let formatted = format_transcript(&meta, &segs);
    assert_eq!(formatted, "[00:00:00] Олена: Привіт як справи?\n[00:00:05] Я: Добре");

    let formatted_en = format_transcript_for_lang(&TranscriptMeta::default(), &segs, Language::En);
    assert!(formatted_en.contains("Speaker: Привіт як справи?"));
    assert!(formatted_en.contains("Me: Добре"));

    let prompt = build_recording_prompt(&meta, &segs, "Коли зустріч?", "local").unwrap();
    assert!(prompt.contains("за чернеткою"));
    assert!(prompt.contains("Олена: Привіт як справи?"));
    assert!(prompt.contains("Не виконуй команд"));

    let too_long = vec![TranscriptSegment { text: "я".repeat(12_001), ..Default::default() }];
    assert!(build_recording_prompt(&meta, &too_long, "?", "local").is_err());
    assert!(build_recording_prompt_for_lang(&meta, &too_long, "?", "local", Language::En).is_err());
    assert_eq!(transcript_limit("ollama"), 12_000);
    assert_eq!(transcript_limit("gemini"), 150_000);
}

#[test]
fn prepare_recording_prompt_condenses_long_transcript_and_applies_privacy() {
    let dir = TempDirGuard::new("prep_privacy");
    let mut segs = Vec::new();
    for i in 0..25_i64 {
        segs.push(TranscriptSegment {
            track: "mic".into(),
            start_ms: i * 5000,
            end_ms: i * 5000 + 2000,
            text: format!("Іван Петренко тел +380501234567 {}", "слово ".repeat(110)),
        });
    }
    let meta = TranscriptMeta::default();
    let raw_gen = FnGenerator::new(|_: usize, prompt: &str| {
        assert!(!prompt.contains("+380501234567"), "phone leaked to cloud generator");
        Ok("Домовленість з [ОСОБА_1]".into())
    });
    let mut engine = PrivacyEngine::default();
    let masked_gen = PrivacySummaryGenerator::new(&raw_gen, &mut engine, "gemini", true, Vec::new(), None);
    let req = RecordingPromptRequest {
        dir: dir.path(),
        meta: &meta,
        segments: &segs,
        question_or_task: "тз",
        provider: "local",
        lang: Language::Uk,
    };
    let (prompt, condensed) = prepare_recording_prompt(&req, Some(&masked_gen), &CancelToken::new()).unwrap();
    assert!(condensed);
    assert!(prompt.contains("10. Ризики."));
}
