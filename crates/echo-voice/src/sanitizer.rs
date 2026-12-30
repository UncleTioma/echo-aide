pub fn clean_text_for_speech(input: &str) -> String {
    let without_blocks = strip_math_blocks(input);
    let without_inline = strip_inline_math(&without_blocks);
    let without_links = strip_markdown_links(&without_inline);

    let mut stripped = String::with_capacity(without_links.len());
    for ch in without_links.chars() {
        if !matches!(ch, '*' | '_' | '~' | '`' | '#' | '>') {
            stripped.push(ch);
        }
    }

    // Go's RE2 `\s` is ASCII-only ([\t\n\f\r ]); NBSP and other Unicode spaces survive
    // inside the text and are removed only at the ends by the final trim.
    let mut collapsed = String::with_capacity(stripped.len());
    let mut in_ws = false;
    for ch in stripped.chars() {
        if matches!(ch, '\t' | '\n' | '\x0c' | '\r' | ' ') {
            if !in_ws {
                collapsed.push(' ');
            }
            in_ws = true;
        } else {
            collapsed.push(ch);
            in_ws = false;
        }
    }
    let cleaned = collapsed.trim().to_string();

    if cleaned.is_empty() && !input.trim().is_empty() {
        return "Відповідь відображено на екрані".to_string();
    }
    cleaned
}

pub fn is_hallucination(text: &str, speech_ms: i64) -> bool {
    if speech_ms >= 2000 {
        return false;
    }
    let normalized = normalize_words(text);
    const EXACT_PHRASES: [&str; 4] =
        ["дякую за перегляд", "дякую за увагу", "підписуйтесь на канал", "продовження в наступній серії"];
    if EXACT_PHRASES.contains(&normalized.as_str()) {
        return true;
    }
    normalized.starts_with("субтитри зроблено") || normalized.starts_with("редактор субтитрів")
}

fn strip_math_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("$$") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        if let Some(end) = after_open.find("$$") {
            out.push(' ');
            rest = &after_open[end + 2..];
        } else {
            out.push_str("$$");
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

fn strip_inline_math(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('$') {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 1..];
        if let Some(end) = find_inline_math_end(after_open) {
            out.push(' ');
            rest = &after_open[end + 1..];
        } else {
            out.push('$');
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

fn find_inline_math_end(after_open: &str) -> Option<usize> {
    for (idx, ch) in after_open.char_indices() {
        if ch == '\n' {
            return None;
        }
        if ch == '$' {
            return if idx > 0 { Some(idx) } else { None };
        }
    }
    None
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_bracket) = rest.find('[') {
        out.push_str(&rest[..open_bracket]);
        let after_open = &rest[open_bracket + 1..];
        let line_end = after_open.find('\n').unwrap_or(after_open.len());
        let same_line = &after_open[..line_end];
        if let Some(close_bracket) = same_line.find("](") {
            let after_paren = &same_line[close_bracket + 2..];
            if let Some(close_paren) = after_paren.find(')') {
                out.push_str(&same_line[..close_bracket]);
                rest = &after_open[close_bracket + 2 + close_paren + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

fn normalize_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_word = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if !in_word && !out.is_empty() {
                out.push(' ');
            }
            // Go lowercases per rune (simple mapping); the first char of the full mapping matches it.
            out.push(ch.to_lowercase().next().unwrap_or(ch));
            in_word = true;
        } else {
            in_word = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_text_for_speech_removes_markdown_and_math() {
        let input = "Площу різностороннього трикутника зазвичай обчислюють **за формулою Герона**, якщо відомі довжини ($a$, $b$ і $c$):\n1. Спочатку знаходять **периметр**:\n   $$p = \\frac{a + b + c}{2}$$\n2. Потім **площу**:\n   $$S = \\sqrt{p(p - a)(p - b)(p - c)}$$";

        let got = clean_text_for_speech(input);
        assert!(!got.contains("**"), "got markdown bold: {got}");
        assert!(!got.contains("$$") && !got.contains("\\frac") && !got.contains("\\sqrt"), "got math syntax: {got}");
    }

    #[test]
    fn clean_text_for_speech_links_and_empty_fallback() {
        assert_eq!(clean_text_for_speech("Дивіться [документацію](https://example.com)."), "Дивіться документацію.");
        assert_eq!(clean_text_for_speech("$$x = 1$$"), "Відповідь відображено на екрані");
        assert_eq!(clean_text_for_speech("   "), "");
    }

    #[test]
    fn clean_text_only_collapses_ascii_whitespace_like_go() {
        // RE2 `\s` does not match NBSP / U+2003; TrimSpace still trims them at the ends.
        assert_eq!(clean_text_for_speech("a\u{a0}\u{a0}b  \t c"), "a\u{a0}\u{a0}b c");
        assert_eq!(clean_text_for_speech("\u{a0} x \u{2003}"), "x");
        // Vertical tab is not RE2 `\s` either.
        assert_eq!(clean_text_for_speech("a\u{b}\u{b}b"), "a\u{b}\u{b}b");
    }

    #[test]
    fn hallucination_dotted_capital_i_lowercases_like_go() {
        // Go: ToLower('İ') = 'i'; full Rust mapping would add a combining dot that splits words.
        assert!(!is_hallucination("İ", 100));
        assert_eq!(normalize_words("İx"), "ix");
    }

    #[test]
    fn hallucination_filtering_matches_duration_and_phrases() {
        assert!(is_hallucination("Дякую за перегляд!", 600));
        assert!(!is_hallucination("Дякую за перегляд!", 2500));
        assert!(is_hallucination("Субтитри зроблено спільнотою.", 500));
        assert!(is_hallucination("Редактор субтитрів Іван", 1000));
        assert!(!is_hallucination("Привіт, як справи?", 500));
    }
}
