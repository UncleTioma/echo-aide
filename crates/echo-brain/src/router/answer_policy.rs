use crate::router::BrainResponse;
use echo_core::chat::ChatMessage;

pub fn is_document_prompt(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    trimmed.starts_with("[ІНСТРУКЦІЯ ДЛЯ АСИСТЕНТА:") || trimmed.contains("=== Документ:")
}

pub fn is_simple_question(prompt: &str, history: &[ChatMessage], has_attachments: bool, hints: &[String]) -> bool {
    if has_attachments || !hints.is_empty() || is_document_prompt(prompt) {
        return false;
    }
    for msg in history {
        if msg.kind == "recording" || msg.widget_type == "recording" {
            return false;
        }
        if msg.widget_data.contains_key("recording_id") || msg.widget_data.contains_key("recording_task") {
            return false;
        }
    }
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains(['\r', '\n', '`']) {
        return false;
    }
    if trimmed.chars().count() > 160 {
        return false;
    }
    if trimmed.split_whitespace().count() > 25 {
        return false;
    }
    for msg in history.iter().rev() {
        if msg.role != "assistant" {
            continue;
        }
        if !msg.kind.is_empty() && msg.kind != "text" {
            continue;
        }
        if !msg.widget_type.is_empty() {
            continue;
        }
        if msg.answered_by == "local" {
            return true;
        }
        return !is_follow_up_prompt(trimmed);
    }
    true
}

pub fn is_follow_up_prompt(prompt: &str) -> bool {
    let cleaned =
        prompt.trim().trim_end_matches(['?', '!', '.', ',', ';', ':']).trim().to_lowercase().replace(['’', 'ʼ'], "'");
    let fields: Vec<&str> = cleaned.split_whitespace().collect();
    if fields.is_empty() {
        return false;
    }
    let normalized = fields.join(" ");
    const FOLLOW_UP_PREFIXES: &[&str] = &[
        "а детальніше",
        "детальніше",
        "докладніше",
        "а докладніше",
        "продовж",
        "продовжи",
        "продовжуй",
        "продовжуйте",
        "далі",
        "що далі",
        "а далі",
        "уточни",
        "уточніть",
        "розкажи більше",
        "розкрий",
        "поясни",
        "поясни детальніше",
        "поясни ще",
        "чому",
        "навіщо",
        "і що",
        "а що",
        "і як",
        "а як",
        "а чому",
        "а коли",
        "а де",
        "скільки ще",
        "ще приклади",
        "інший варіант",
        "перепиши",
        "скороти",
        "переклади",
        "зроби коротше",
        "more",
        "continue",
        "explain",
        "why",
        "elaborate",
        "rewrite",
        "translate",
    ];
    for pfx in FOLLOW_UP_PREFIXES {
        if normalized == *pfx
            || normalized.starts_with(&format!("{pfx} "))
            || normalized.starts_with(&format!("{pfx},"))
        {
            return true;
        }
    }
    if normalized == "а хто" && fields.len() <= 2 {
        return true;
    }
    if fields.len() <= 4 {
        const ANAPHORS: &[&str] = &[
            "це",
            "цього",
            "цьому",
            "цим",
            "цією",
            "цей",
            "ця",
            "ці",
            "те",
            "того",
            "тому",
            "той",
            "його",
            "її",
            "їх",
            "ньому",
            "ній",
            "них",
            "таке",
            "такий",
            "така",
            "такі",
            "там",
            "тут",
            "it",
            "this",
            "that",
            "they",
            "them",
            "its",
            "there",
            "here",
        ];
        for tok in fields {
            let clean_tok = tok.trim_matches([',', '.', '!', '?', ';', ':', '"', '\'', '`', '(', ')', '«', '»']);
            if ANAPHORS.contains(&clean_tok) {
                return true;
            }
        }
    }
    false
}

pub fn looks_looped(text: &str) -> bool {
    let words = word_spans(text);
    if find_phrase_loop(&words).is_some() {
        return true;
    }
    let sentences = split_normalized_sentences(text);
    let mut prev = String::new();
    let mut run = 0usize;
    for s in sentences {
        if s == prev {
            run += 1;
            if run >= 3 {
                return true;
            }
            continue;
        }
        prev = s;
        run = 1;
    }
    false
}

fn push_normalized_sentence(raw: &str, out: &mut Vec<String>) {
    let cleaned = raw.trim_matches([' ', '\t', '\r', '\n', '.', ',', '!', '?', ';', ':', '—', '-', '–']);
    let fields: Vec<&str> = cleaned.split_whitespace().collect();
    if !fields.is_empty() {
        out.push(fields.join(" ").to_lowercase());
    }
}

fn split_normalized_sentences(text: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut start_byte = 0usize;
    for (idx, &(byte_idx, ch)) in chars.iter().enumerate() {
        match ch {
            '\n' | '\r' | '!' | '?' => {
                push_normalized_sentence(&text[start_byte..byte_idx], &mut out);
                start_byte = byte_idx + ch.len_utf8();
            }
            '.' => {
                let prev_digit = idx > 0 && chars[idx - 1].1.is_ascii_digit();
                let next_digit = idx + 1 < chars.len() && chars[idx + 1].1.is_ascii_digit();
                if prev_digit && next_digit {
                    continue;
                }
                push_normalized_sentence(&text[start_byte..byte_idx], &mut out);
                start_byte = byte_idx + 1;
            }
            _ => {}
        }
    }
    push_normalized_sentence(&text[start_byte..], &mut out);
    out
}

struct WordSpan {
    norm: String,
    end: usize,
}

fn word_spans(text: &str) -> Vec<WordSpan> {
    let mut out = Vec::new();
    let mut token_start: Option<usize> = None;
    for (byte_idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(start) = token_start.take() {
                push_word_span(&text[start..byte_idx], byte_idx, &mut out);
            }
        } else if token_start.is_none() {
            token_start = Some(byte_idx);
        }
    }
    if let Some(start) = token_start {
        push_word_span(&text[start..], text.len(), &mut out);
    }
    out
}

fn push_word_span(slice: &str, end: usize, out: &mut Vec<WordSpan>) {
    let norm = slice.trim_matches(['.', ',', '!', '?', ';', ':', '(', ')', '"', '«', '»', '—', '–']).to_lowercase();
    out.push(WordSpan { norm, end });
}

fn find_phrase_loop(words: &[WordSpan]) -> Option<(usize, usize)> {
    for i in 0..words.len() {
        for n in 1..=8 {
            if i + n > words.len() {
                break;
            }
            let need = if n == 1 { 5 } else { 4 };
            let mut reps = 1;
            while i + (reps + 1) * n <= words.len() && same_block(words, i, i + reps * n, n) {
                reps += 1;
            }
            if reps >= need {
                return Some((i, n));
            }
        }
    }
    None
}

fn same_block(words: &[WordSpan], a: usize, b: usize, n: usize) -> bool {
    (0..n).all(|k| !words[a + k].norm.is_empty() && words[a + k].norm == words[b + k].norm)
}

pub fn trim_loop(text: &str) -> String {
    let words = word_spans(text);
    let Some((start, size)) = find_phrase_loop(&words) else {
        return text.to_string();
    };
    let end = words[start + size - 1].end;
    let mut out = text[..end].trim_end_matches([' ', '\t', '\r', '\n', ',', ';', ':', '-', '—', '–']).to_string();
    if !out.ends_with(['.', '!', '?']) {
        out.push('…');
    }
    out
}

pub fn drop_looped_tail(resp: &mut BrainResponse) {
    if !resp.has_function_call && looks_looped(&resp.text_response) {
        resp.text_response = trim_loop(&resp.text_response);
    }
}
