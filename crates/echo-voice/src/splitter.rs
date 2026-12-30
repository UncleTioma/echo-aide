use crate::sanitizer::clean_text_for_speech;

pub fn split_sentences(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }

    let mut sentences = Vec::new();
    let mut seg_start = 0;
    let mut prev_ch: Option<char> = None;

    for (idx, ch) in text.char_indices() {
        let end = idx + ch.len_utf8();
        if ch == '\n' {
            let cleaned = clean_text_for_speech(text[seg_start..end].trim());
            if !cleaned.is_empty() {
                sentences.push(cleaned);
            }
            seg_start = end;
            prev_ch = Some(ch);
            continue;
        }

        if matches!(ch, '.' | '!' | '?' | ':' | ';') {
            let next_ch = text[end..].chars().next();
            let is_middle_of_ellipsis = ch == '.' && next_ch == Some('.');
            let is_number = ch == '.' && prev_ch.is_some_and(char::is_numeric) && next_ch.is_some_and(char::is_numeric);

            if !is_middle_of_ellipsis && !is_number && next_ch.is_none_or(char::is_whitespace) {
                let cleaned = clean_text_for_speech(text[seg_start..end].trim());
                if !cleaned.is_empty() {
                    sentences.push(cleaned);
                }
                seg_start = end;
            }
        }

        prev_ch = Some(ch);
    }

    if seg_start < text.len() {
        let cleaned = clean_text_for_speech(text[seg_start..].trim());
        if !cleaned.is_empty() {
            sentences.push(cleaned);
        }
    }

    sentences
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_sentences_cases() {
        let cases: [(&str, &[&str]); 4] = [
            ("Привіт! Як твої справи? Все добре.", &["Привіт!", "Як твої справи?", "Все добре."]),
            ("Версія 0.13.0 вже доступна. Завантажте зараз!", &["Версія 0.13.0 вже доступна.", "Завантажте зараз!"]),
            ("Це одне речення без крапки в кінці", &["Це одне речення без крапки в кінці"]),
            ("Перше речення...\nДруге речення!", &["Перше речення...", "Друге речення!"]),
        ];

        for (input, want) in cases {
            let got = split_sentences(input);
            let want_vec: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
            assert_eq!(got, want_vec, "input={input:?}");
        }

        assert!(split_sentences("   ").is_empty());
    }
}
