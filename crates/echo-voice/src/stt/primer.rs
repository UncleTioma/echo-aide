use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::vad::{VadConfig, VadDetector};
use crate::wav::decode_wav;

use super::SttError;

pub const PRIMER_TEXT: &str = "Привіт, Ехо! Ось моя команда українською.";
pub const PRIMER_MAX_SPEECH: Duration = Duration::from_secs(4);
pub const PRIMER_GAP: Duration = Duration::from_millis(350);
pub const PRIMER_PRE_ROLL: Duration = Duration::from_millis(250);
pub const PRIMER_POST_ROLL: Duration = Duration::from_millis(350);
pub const PRIMER_CUTOFF_MARGIN: Duration = Duration::from_millis(200);
pub const PRIMER_SAMPLE_RATE: u32 = 16_000;
/// [`PRIMER_TEXT`] said by a synthesized voice, mono 16 kHz; `assets/README.md` says which and how.
pub const EMBEDDED_PRIMER_UK: &[u8] = include_bytes!("../../assets/stt_primer_uk.wav");
pub const PRIMER_TAIL_STEMS: [&str; 2] = ["команд", "українськ"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParakeetToken {
    pub t0: i32,
    pub word_start: bool,
    pub text: String,
}

pub fn primer_samples(d: Duration) -> usize {
    (d.as_nanos() * u128::from(PRIMER_SAMPLE_RATE) / 1_000_000_000) as usize
}

pub fn decode_wav_mono_16k(bytes: &[u8]) -> Result<Vec<f32>, SttError> {
    let audio = decode_wav(bytes).map_err(|e| SttError::InvalidAudio(e.to_string()))?;
    if audio.sample_rate != PRIMER_SAMPLE_RATE || audio.channels != 1 {
        return Err(SttError::InvalidAudio("expected mono 16 kHz PCM16 WAV".into()));
    }
    Ok(audio.samples.into_iter().map(|s| f32::from(s) / 32768.0).collect())
}

pub fn load_primer(language: &str, search_dirs: &[&Path]) -> Option<Vec<f32>> {
    let env_flag = std::env::var("ECHO_PARAKEET_PRIMER").ok();
    let env_path = std::env::var_os("ECHO_PARAKEET_PRIMER_WAV");
    load_primer_with(language, env_flag.as_deref(), env_path.as_deref().map(Path::new), None, search_dirs)
}

pub fn load_primer_with(
    language: &str,
    env_flag: Option<&str>,
    env_wav_path: Option<&Path>,
    embedded_wav: Option<&[u8]>,
    search_dirs: &[&Path],
) -> Option<Vec<f32>> {
    if language != "uk" {
        return None;
    }
    if env_flag.is_some_and(|flag| matches!(flag.to_ascii_lowercase().as_str(), "0" | "off" | "false")) {
        return None;
    }
    if let Some(pcm) = embedded_wav.and_then(|bytes| decode_wav_mono_16k(bytes).ok()) {
        return Some(pcm);
    }
    if let Some(pcm) = env_wav_path
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| decode_wav_mono_16k(&bytes).ok())
    {
        return Some(pcm);
    }
    for dir in search_dirs {
        let candidate = dir.join("stt_primer_uk.wav");
        if let Some(pcm) = fs::read(&candidate).ok().and_then(|bytes| decode_wav_mono_16k(&bytes).ok()) {
            return Some(pcm);
        }
    }
    None
}

pub fn frame_rms_f32(frame: &[f32]) -> f64 {
    if frame.is_empty() {
        return 0.0;
    }
    let mut energy = 0.0_f64;
    for &sample in frame {
        let s = f64::from(sample);
        energy += s * s;
    }
    (energy / frame.len() as f64).sqrt()
}

pub fn voiced_span(pcm: &[f32], threshold: f64, frame: usize) -> Option<(usize, usize)> {
    if frame == 0 || pcm.is_empty() {
        return None;
    }
    let mut span: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < pcm.len() {
        let j = (i + frame).min(pcm.len());
        if frame_rms_f32(&pcm[i..j]) >= threshold {
            span = Some(match span {
                Some((start, _)) => (start, j),
                None => (i, j),
            });
        }
        i = j;
    }
    span
}

pub fn speech_duration_ms_i16(samples: &[i16], cfg: VadConfig) -> i64 {
    let frame = (cfg.sample_rate as usize * cfg.frame_duration_ms as usize) / 1000;
    if frame == 0 || samples.is_empty() {
        return 0;
    }
    let mut voiced_frames = 0_i64;
    for chunk in samples.chunks(frame) {
        if VadDetector::calculate_rms(chunk) >= cfg.energy_threshold {
            voiced_frames += 1;
        }
    }
    voiced_frames * i64::from(cfg.frame_duration_ms)
}

pub fn speech_duration_ms_f32(pcm: &[f32], cfg: VadConfig) -> i64 {
    let frame = (cfg.sample_rate as usize * cfg.frame_duration_ms as usize) / 1000;
    if frame == 0 || pcm.is_empty() {
        return 0;
    }
    let mut voiced_frames = 0_i64;
    for chunk in pcm.chunks(frame) {
        if frame_rms_f32(chunk) >= cfg.energy_threshold {
            voiced_frames += 1;
        }
    }
    voiced_frames * i64::from(cfg.frame_duration_ms)
}

pub fn trim_to_speech(pcm: &[f32], cfg: VadConfig) -> Option<(Vec<f32>, i64)> {
    let frame = (cfg.sample_rate as usize * cfg.frame_duration_ms as usize) / 1000;
    let (start, end) = voiced_span(pcm, cfg.energy_threshold, frame)?;
    let pre = (PRIMER_PRE_ROLL.as_nanos() * u128::from(cfg.sample_rate) / 1_000_000_000) as usize;
    let post = (PRIMER_POST_ROLL.as_nanos() * u128::from(cfg.sample_rate) / 1_000_000_000) as usize;
    let trimmed_start = start.saturating_sub(pre);
    let trimmed_end = (end + post).min(pcm.len());
    let slice = &pcm[trimmed_start..trimmed_end];
    let speech_ms = speech_duration_ms_f32(slice, cfg);
    Some((slice.to_vec(), speech_ms))
}

pub fn build_primed_pcm(primer: &[f32], pcm: &[f32]) -> Option<(Vec<f32>, i32)> {
    let cfg = VadConfig::default();
    let frame = (cfg.sample_rate as usize * cfg.frame_duration_ms as usize) / 1000;
    let (start, end) = voiced_span(pcm, cfg.energy_threshold, frame)?;
    if end - start > primer_samples(PRIMER_MAX_SPEECH) {
        return None;
    }
    let start = start.saturating_sub(primer_samples(PRIMER_PRE_ROLL));
    let end = (end + primer_samples(PRIMER_POST_ROLL)).min(pcm.len());
    let gap = primer_samples(PRIMER_GAP);
    let mut out = Vec::with_capacity(primer.len() + gap + (end - start));
    out.extend_from_slice(primer);
    out.resize(primer.len() + gap, 0.0);
    out.extend_from_slice(&pcm[start..end]);

    let cutoff_cs =
        ((primer.len() as f64 / f64::from(PRIMER_SAMPLE_RATE) + PRIMER_CUTOFF_MARGIN.as_secs_f64()) * 100.0).round()
            as i32;
    Some((out, cutoff_cs))
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn find_word_key<'a>(haystack: &'a str, key: &str) -> Option<&'a str> {
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(key) {
        let abs = offset + pos;
        let boundary_ok = abs == 0 || !is_word_char(haystack.as_bytes()[abs - 1]);
        if boundary_ok {
            return Some(&haystack[abs + key.len()..]);
        }
        offset = abs + 1;
    }
    None
}

enum TokenLine {
    Skip,
    Token(ParakeetToken),
    Malformed,
}

fn parse_parakeet_token_line(line: &str) -> TokenLine {
    let trimmed = line.trim_end_matches('\r');
    let rest = trimmed.trim_start();
    let Some(after_open) = rest.strip_prefix('[') else {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    };
    let after_space = after_open.trim_start();
    let digits_len = after_space.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    }
    let Some(after_bracket) = after_space[digits_len..].strip_prefix(']') else {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    };

    let Some(after_t0_eq) = find_word_key(after_bracket, "t0=") else {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    };
    let t0_part = after_t0_eq.trim_start();
    let t0_digits = t0_part.bytes().take_while(u8::is_ascii_digit).count();
    if t0_digits == 0 {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    }
    let Ok(t0) = t0_part[..t0_digits].parse::<i32>() else {
        return TokenLine::Malformed;
    };
    let after_t0 = &t0_part[t0_digits..];
    if !after_t0.starts_with(char::is_whitespace) {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    }

    let Some(after_ws_eq) = find_word_key(after_t0, "word_start=") else {
        return if trimmed.contains("word_start=") { TokenLine::Malformed } else { TokenLine::Skip };
    };
    let (word_start, after_bool) = if let Some(s) = after_ws_eq.strip_prefix("true") {
        (true, s)
    } else if let Some(s) = after_ws_eq.strip_prefix("false") {
        (false, s)
    } else {
        return TokenLine::Malformed;
    };

    let ws_len = after_bool.chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum::<usize>();
    if ws_len == 0 {
        return TokenLine::Malformed;
    }
    let quoted = after_bool[ws_len..].trim_end();
    let Some(inner) = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return TokenLine::Malformed;
    };

    TokenLine::Token(ParakeetToken { t0, word_start, text: inner.to_string() })
}

pub fn parse_parakeet_tokens(stderr: &str) -> Option<Vec<ParakeetToken>> {
    let mut tokens: Vec<ParakeetToken> = Vec::new();
    for line in stderr.split('\n') {
        match parse_parakeet_token_line(line) {
            TokenLine::Token(token) => {
                if tokens.last().is_some_and(|prev| token.t0 < prev.t0) {
                    return None;
                }
                tokens.push(token);
            }
            TokenLine::Skip => {}
            TokenLine::Malformed => return None,
        }
    }
    (!tokens.is_empty()).then_some(tokens)
}

pub fn trim_primer_result(text: &str) -> String {
    let trimmed = text.trim_start_matches(|c: char| c.is_whitespace() || ",.!?;:…—-".contains(c));
    let mut out = String::with_capacity(trimmed.len());
    let mut uppercased = false;
    for ch in trimmed.chars() {
        if !uppercased && ch.is_alphabetic() {
            for up in ch.to_uppercase() {
                out.push(up);
            }
            uppercased = true;
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn text_after_cutoff(tokens: &[ParakeetToken], cutoff_cs: i32) -> String {
    let mut words = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let mut j = i + 1;
        if !tokens[i].word_start {
            while j < tokens.len() && !tokens[j].word_start {
                j += 1;
            }
            if j < tokens.len() {
                j += 1;
            }
        }
        while j < tokens.len() && !tokens[j].word_start {
            j += 1;
        }
        if tokens[i].t0 >= cutoff_cs {
            let mut word = String::new();
            for token in &tokens[i..j] {
                word.push_str(&token.text.replace('▁', ""));
            }
            words.push(word);
        }
        i = j;
    }
    trim_primer_result(&words.join(" "))
}

pub fn normalize_primer_word(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for ch in word.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        match lower {
            '.' | ',' | '!' | '?' | ';' | ':' | '…' | '"' | '«' | '»' | '(' | ')' | '—' | '-' | 'ь' | 'ъ'
            | '\'' | '’' | 'ʼ' => {}
            'і' | 'ї' | 'ы' => out.push('и'),
            'є' | 'э' | 'ё' => out.push('е'),
            other => out.push(other),
        }
    }
    out
}

pub fn strip_primer_echo(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let first = normalize_primer_word(PRIMER_TAIL_STEMS[0]);
    let second = normalize_primer_word(PRIMER_TAIL_STEMS[1]);
    for i in 1..words.len().min(8) {
        if normalize_primer_word(words[i - 1]).starts_with(&first)
            && normalize_primer_word(words[i]).starts_with(&second)
        {
            return trim_primer_result(&words[i + 1..].join(" "));
        }
    }
    text.to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wav::encode_wav_f32_mono;
    use std::f64::consts::PI;

    pub(crate) fn primer_test_signal(before: f64, speech: f64, after: f64) -> Vec<f32> {
        let total = ((before + speech + after) * 16_000.0) as usize;
        let start = (before * 16_000.0) as usize;
        let end = ((before + speech) * 16_000.0) as usize;
        let mut pcm = vec![0.0_f32; total];
        for (i, slot) in pcm.iter_mut().enumerate().take(end).skip(start) {
            *slot = (0.3 * (2.0 * PI * 440.0 * i as f64 / 16_000.0).sin()) as f32;
        }
        pcm
    }

    #[test]
    fn decode_wav_mono_16k_cases() {
        let pcm = [-1.0_f32, -0.3, 0.0, 0.3, 1.0];
        let wav = encode_wav_f32_mono(&pcm, 16_000);

        let mut with_list = Vec::new();
        with_list.extend_from_slice(&wav[..36]);
        with_list.extend_from_slice(b"LIST");
        with_list.extend_from_slice(&1_u32.to_le_bytes());
        with_list.extend_from_slice(b"x\0");
        with_list.extend_from_slice(&wav[36..]);
        let riff_len = (with_list.len() - 8) as u32;
        with_list[4..8].copy_from_slice(&riff_len.to_le_bytes());

        for input in [&wav, &with_list] {
            let got = decode_wav_mono_16k(input).unwrap();
            assert_eq!(got.len(), pcm.len());
            for (i, (&g, &p)) in got.iter().zip(&pcm).enumerate() {
                assert!((f64::from(g - p)).abs() <= 1.0 / 32768.0, "sample {i}: {g} != {p}");
            }
        }

        for (name, offset, val_u32, is_u32) in [
            ("non-PCM", 20, 3_u32, false),
            ("stereo", 22, 2_u32, false),
            ("rate", 24, 44_100_u32, true),
            ("8-bit", 34, 8_u32, false),
        ] {
            let mut bad = wav.clone();
            if is_u32 {
                bad[offset..offset + 4].copy_from_slice(&val_u32.to_le_bytes());
            } else {
                bad[offset..offset + 2].copy_from_slice(&(val_u32 as u16).to_le_bytes());
            }
            assert!(decode_wav_mono_16k(&bad).is_err(), "{name} accepted");
        }

        for bad in [&[][..], &wav[..11], &wav[..wav.len() - 1]] {
            assert!(decode_wav_mono_16k(bad).is_err(), "accepted truncated WAV");
        }
    }

    #[test]
    fn voiced_span_detects_speech_and_rejects_silence() {
        let sig = primer_test_signal(1.0, 0.5, 1.0);
        let (start, end) = voiced_span(&sig, VadConfig::default().energy_threshold, 480).unwrap();
        assert!((start as i64 - 16_000).abs() <= 480, "start={start}");
        assert!((end as i64 - 24_000).abs() <= 480, "end={end}");
        assert!(voiced_span(&vec![0.0_f32; 16_000], 0.006, 480).is_none());
    }

    #[test]
    fn build_primed_pcm_cases() {
        let primer = primer_test_signal(0.0, 1.0, 0.0);
        let pcm = primer_test_signal(1.0, 1.0, 1.0);
        let (out, cutoff) = build_primed_pcm(&primer, &pcm).unwrap();
        let want_len =
            primer.len() + primer_samples(PRIMER_GAP) + 16_000 + primer_samples(PRIMER_PRE_ROLL + PRIMER_POST_ROLL);
        assert!((out.len() as i64 - want_len as i64).abs() <= 480, "len={} want~{want_len}", out.len());
        assert_eq!(cutoff, 120);
        assert_eq!(&out[..primer.len()], primer.as_slice());
        assert!(out[primer.len()..primer.len() + primer_samples(PRIMER_GAP)].iter().all(|&s| s == 0.0));

        assert!(build_primed_pcm(&primer, &primer_test_signal(1.0, 5.0, 1.0)).is_none());
        assert!(build_primed_pcm(&primer, &vec![0.0_f32; 16_000]).is_none());
        assert!(build_primed_pcm(&primer, &primer_test_signal(0.0, 1.0, 1.0)).is_some());

        let (_, cutoff_short) = build_primed_pcm(&primer[..12345], &pcm).unwrap();
        assert_eq!(cutoff_short, ((12345.0_f64 / 16_000.0 + 0.2) * 100.0).round() as i32);
    }

    #[test]
    fn parakeet_tokens_parsing_and_cutoff() {
        let raw = include_str!("testdata/parakeet_ps_primed.txt");
        let fixture = raw.replace("\r\n", "\n");
        let tokens = parse_parakeet_tokens(&fixture).unwrap();
        assert_eq!(tokens.len(), 27);

        let crlf = parse_parakeet_tokens(&fixture.replace('\n', "\r\n")).unwrap();
        assert_eq!(tokens, crlf);

        for (cutoff, want) in [
            (0, "Привіт, ехо! Ось моя команда українською. Тихіше."),
            (440, "Тихіше."),
            (340, "Тихіше."),
            (600, ""),
        ] {
            assert_eq!(text_after_cutoff(&tokens, cutoff), want, "cutoff {cutoff}");
        }

        for bad in [
            "ggml logs",
            "[0] t0=20 t1=30 word_start=true \"▁А\"\n[1] t0=10 t1=20 word_start=true \"▁Б\"",
            "[0] t0=oops word_start=true \"▁А\"",
        ] {
            assert!(parse_parakeet_tokens(bad).is_none(), "accepted {bad:?}");
        }

        let quoted = parse_parakeet_tokens(r#"[0] t0=0 t1=1 word_start=true "▁кажи \"так\"""#).unwrap();
        assert_eq!(quoted[0].text, r#"▁кажи \"так\""#);

        let synthetic = vec![
            ParakeetToken { t0: 0, word_start: true, text: "▁будь".into() },
            ParakeetToken { t0: 10, word_start: true, text: "▁ласка".into() },
            ParakeetToken { t0: 20, word_start: false, text: ",".into() },
            ParakeetToken { t0: 30, word_start: true, text: "▁гучніше".into() },
        ];
        assert_eq!(text_after_cutoff(&synthetic, 30), "Гучніше");

        let leading = vec![
            ParakeetToken { t0: 0, word_start: false, text: ",".into() },
            ParakeetToken { t0: 10, word_start: true, text: "▁тихіше".into() },
            ParakeetToken { t0: 20, word_start: false, text: ".".into() },
        ];
        assert_eq!(text_after_cutoff(&leading, 0), "Тихіше.");
        assert_eq!(text_after_cutoff(&leading, 5), "");
    }

    #[test]
    fn strip_primer_echo_cases() {
        for (input, want) in [
            ("Привіт, ахо! Ось моя команда українською. Тихіше.", "Тихіше."),
            ("команда українською тихіше", "Тихіше"),
            ("Команда украинськой. Вимкни звук", "Вимкни звук"),
            ("команда украинской. Вимкни звук", "Вимкни звук"),
            ("переклади українською привіт", "переклади українською привіт"),
            ("Тихіше.", "Тихіше."),
            ("один два три чотири п'ять шість команда українською тихіше", "Тихіше"),
            (
                "один два три чотири п'ять шість сім команда українською",
                "один два три чотири п'ять шість сім команда українською",
            ),
        ] {
            assert_eq!(strip_primer_echo(input), want, "input={input:?}");
        }
    }
}
