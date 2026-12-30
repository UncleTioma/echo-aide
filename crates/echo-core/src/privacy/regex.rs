use super::{word_boundary, Entity};
use ::regex::Regex;
use std::sync::OnceLock;

fn patterns() -> &'static Vec<(&'static str, Regex)> {
    static PATTERNS: OnceLock<Vec<(&str, Regex)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            ("EMAIL", r"(?i)[a-z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?\.[a-z]{2,}"),
            ("IBAN", r"(?i)UA[0-9]{27}"),
            ("CARD", r"[0-9](?:[ -]?[0-9]){15}"),
            ("PHONE", r"(?:\+38[\s\p{P}]*)?0(?:[\s\p{P}]*[0-9]){9}"),
            ("ID", r"[А-ЯІЇЄҐа-яіїєґ]{2}[ ]?[0-9]{6}"),
            ("ID", r"[0-9]{10}"),
            ("ID", r"[0-9]{9}"),
        ]
        .into_iter()
        .map(|(kind, pattern)| (kind, Regex::new(pattern).expect("constant privacy regex")))
        .collect()
    })
}

pub fn regex_entities(text: &str) -> Vec<Entity> {
    let mut occupied: Vec<(usize, usize)> = Vec::new();
    let mut result = Vec::new();
    for (kind, pattern) in patterns() {
        let mut offset = 0;
        while let Some(hit) = pattern.find_at(text, offset) {
            // Rejected candidates can overlap a valid card following an IBAN.
            offset = hit.start() + text[hit.start()..].chars().next().map_or(1, char::len_utf8);
            let (start, end) = (hit.start(), hit.end());
            if !word_boundary(text, start, end)
                || occupied.iter().any(|(a, b)| start < *b && end > *a)
                || (*kind == "CARD" && !luhn(hit.as_str()))
            {
                continue;
            }
            offset = end;
            occupied.push((start, end));
            result.push(Entity::new(hit.as_str(), kind));
        }
    }
    static COMPANY: OnceLock<Regex> = OnceLock::new();
    let company =
        COMPANY.get_or_init(|| Regex::new(r"(?i)(?:ЄДРПОУ|код)[\s:№-]+([0-9]{8})").expect("constant company regex"));
    for caps in company.captures_iter(text) {
        if let (Some(all), Some(code)) = (caps.get(0), caps.get(1)) {
            if word_boundary(text, all.start(), all.end()) && word_boundary(text, code.start(), code.end()) {
                result.push(Entity::new(code.as_str(), "ID"));
            }
        }
    }
    result
}

pub fn luhn(value: &str) -> bool {
    let digits: Vec<_> = value.chars().filter(|c| *c != ' ' && *c != '-').collect();
    if digits.len() != 16 || !digits.iter().all(char::is_ascii_digit) || digits.iter().all(|c| *c == '0') {
        return false;
    }
    let sum = digits
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut n = *c as u32 - '0' as u32;
            if i % 2 == 0 {
                n *= 2;
                if n > 9 {
                    n -= 9;
                }
            }
            n
        })
        .sum::<u32>();
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_overlapping_candidates_do_not_consume_a_card() {
        let entities = regex_entities("1234 4111 1111 1111 1111");
        assert!(entities.iter().any(|e| e.kind == "CARD" && e.text == "4111 1111 1111 1111"));
        assert!(!regex_entities("x4111111111111111y").iter().any(|e| e.kind == "CARD"));
    }
}
