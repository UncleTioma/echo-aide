use super::Entity;
use std::collections::BTreeSet;

fn title_word(word: &[char]) -> bool {
    const POLITE: &[&str] = &[
        "вас",
        "вам",
        "вами",
        "ваш",
        "ваша",
        "ваше",
        "ваші",
        "вашого",
        "вашої",
        "вашим",
        "вашій",
        "вашу",
        "вашими",
        "вашому",
        "ваших",
    ];
    word.len() >= 2
        && word.iter().filter(|c| c.is_alphabetic()).count() >= 3
        && word[0].is_uppercase()
        && word[1].is_lowercase()
        && !POLITE.contains(&word.iter().collect::<String>().to_lowercase().as_str())
}

fn sentence_start(chars: &[char], index: usize) -> bool {
    for c in chars[..index].iter().rev() {
        if "\n\r".contains(*c) {
            return true;
        }
        if " \t«\"“„'(—–-".contains(*c) {
            continue;
        }
        return ".!?…:]".contains(*c);
    }
    true
}

pub fn proper_noun_entities(text: &str) -> Vec<Entity> {
    let chars: Vec<_> = text.chars().collect();
    let mut words = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && (chars[i].is_alphabetic() || "'’ʼ-".contains(chars[i])) {
            i += 1;
        }
        let mut end = i;
        while end > start && !chars[end - 1].is_alphabetic() {
            end -= 1;
        }
        words.push((start, end, !sentence_start(&chars, start) && title_word(&chars[start..end])));
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    let mut add = |start, end| {
        let value: String = chars[start..end].iter().collect();
        if seen.insert(value.to_lowercase()) {
            result.push(Entity::new(&value, "OTHER"));
        }
    };
    i = 0;
    while i < words.len() {
        if !words[i].2 {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < words.len() && words[j].2 && chars[words[j - 1].1..words[j].0] == [' '] {
            j += 1;
        }
        add(words[i].0, words[j - 1].1);
        if j - i > 1 {
            for word in &words[i..j] {
                add(word.0, word.1);
            }
        }
        i = j;
    }
    result
}
