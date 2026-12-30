//! Reply text to the pieces that are synthesized one by one.

use crate::splitter::split_sentences;

/// Longest piece in characters: a run-on sentence would delay the first sound.
pub const MAX_CHUNK_CHARS: usize = 300;

pub fn speech_chunks(text: &str) -> Vec<String> {
    // Lines without a letter or digit (code fences, rules) have nothing to say.
    let text: Vec<&str> = text.lines().filter(|l| l.chars().any(char::is_alphanumeric)).collect();
    let mut out = Vec::new();
    // Bold marks after a full stop would hide the end of the sentence.
    for sentence in split_sentences(&text.join("\n").replace("**", "")) {
        if sentence.chars().any(char::is_alphanumeric) {
            split_long(&sentence, &mut out);
        }
    }
    out
}

/// Cuts after a comma if there is one in the window, else at a space, else mid-word.
fn split_long(mut s: &str, out: &mut Vec<String>) {
    while let Some((limit, _)) = s.char_indices().nth(MAX_CHUNK_CHARS) {
        let window = &s[..limit];
        let cut = window.rfind(", ").map(|i| i + 1).or_else(|| window.rfind(' ')).unwrap_or(limit);
        let cut = if cut == 0 { limit } else { cut };
        out.push(s[..cut].trim().to_string());
        s = s[cut..].trim_start();
    }
    if !s.is_empty() {
        out.push(s.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_split_into_sentences() {
        let got = speech_chunks("**Done.** Two files!\n```\n---\nГотово? Так.");
        assert_eq!(got, ["Done.", "Two files!", "Готово?", "Так."]);
        assert!(speech_chunks("  \n```\n").is_empty());
    }

    #[test]
    fn long_sentences_are_cut_at_commas_and_spaces() {
        let text = format!("{}, {}", "слово ".repeat(30).trim(), "word ".repeat(100).trim());
        let got = speech_chunks(&text);
        assert!(got.len() >= 3);
        assert!(got[0].ends_with(','), "{:?}", got[0]);
        assert!(got.iter().all(|c| c.chars().count() <= MAX_CHUNK_CHARS));
        assert_eq!(got.join(" "), text);
        let solid = "а".repeat(700);
        assert_eq!(speech_chunks(&solid).iter().map(|c| c.chars().count()).collect::<Vec<_>>(), [300, 300, 100]);
    }
}
