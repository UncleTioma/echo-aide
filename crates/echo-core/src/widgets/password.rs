use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

const UPPERCASE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWERCASE: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const NUMBERS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()_+-=[]{}|;:,.<>?";
const AMBIGUOUS: &[u8] = b"1lI0Oo";

static DICEWARE_WORDS: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| include_str!("../../data/diceware.txt").split_whitespace().collect());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PassMode {
    #[default]
    Password,
    Passphrase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PassPreset {
    Pin,
    Readable,
    Balanced,
    Secure,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordOptions {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub numbers: bool,
    pub symbols: bool,
    pub no_ambiguous: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 16,
            uppercase: true,
            lowercase: true,
            numbers: true,
            symbols: true,
            no_ambiguous: false,
        }
    }
}

impl PasswordOptions {
    pub fn from_preset(preset: PassPreset) -> Self {
        match preset {
            PassPreset::Pin => Self {
                length: 6,
                uppercase: false,
                lowercase: false,
                numbers: true,
                symbols: false,
                no_ambiguous: false,
            },
            PassPreset::Readable => Self {
                length: 16,
                uppercase: true,
                lowercase: true,
                numbers: true,
                symbols: true,
                no_ambiguous: true,
            },
            PassPreset::Balanced => Self {
                length: 16,
                uppercase: true,
                lowercase: true,
                numbers: true,
                symbols: false,
                no_ambiguous: false,
            },
            PassPreset::Secure => Self {
                length: 24,
                uppercase: true,
                lowercase: true,
                numbers: true,
                symbols: true,
                no_ambiguous: false,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassphraseOptions {
    pub word_count: usize,
    pub separator: String,
    pub include_number: bool,
    pub capitalize: bool,
}

impl Default for PassphraseOptions {
    fn default() -> Self {
        Self { word_count: 4, separator: "-".into(), include_number: true, capitalize: true }
    }
}

struct ByteRng<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ByteRng<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn next_u8(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn next_usize(&mut self, max: usize) -> Option<usize> {
        if max <= 1 {
            return Some(0);
        }
        if max <= 256 {
            let limit = (256 / max) * max;
            loop {
                let b = usize::from(self.next_u8()?);
                if b < limit {
                    return Some(b % max);
                }
            }
        }
        if max <= 65536 {
            let limit = (65536 / max) * max;
            loop {
                let hi = usize::from(self.next_u8()?);
                let lo = usize::from(self.next_u8()?);
                let v = (hi << 8) | lo;
                if v < limit {
                    return Some(v % max);
                }
            }
        }
        None
    }
}

fn filter_ambiguous(chars: &[u8], no_ambiguous: bool) -> Vec<u8> {
    if !no_ambiguous {
        return chars.to_vec();
    }
    chars.iter().copied().filter(|b| !AMBIGUOUS.contains(b)).collect()
}

pub fn generate_password(random: &[u8], opts: &PasswordOptions) -> Option<String> {
    let length = opts.length.clamp(4, 64);
    let mut rng = ByteRng::new(random);
    let mut pool = Vec::new();
    let mut out = Vec::with_capacity(length);

    let sets = [
        (opts.uppercase, UPPERCASE),
        (opts.lowercase, LOWERCASE),
        (opts.numbers, NUMBERS),
        (opts.symbols, SYMBOLS),
    ];
    for (enabled, chars) in sets {
        if !enabled {
            continue;
        }
        let filtered = filter_ambiguous(chars, opts.no_ambiguous);
        if !filtered.is_empty() {
            let idx = rng.next_usize(filtered.len())?;
            out.push(filtered[idx]);
            pool.extend_from_slice(&filtered);
        }
    }

    if pool.is_empty() {
        let mut fallback = filter_ambiguous(LOWERCASE, opts.no_ambiguous);
        fallback.extend(filter_ambiguous(NUMBERS, opts.no_ambiguous));
        if fallback.is_empty() {
            fallback.extend_from_slice(LOWERCASE);
        }
        pool = fallback;
    }

    while out.len() < length {
        let idx = rng.next_usize(pool.len())?;
        out.push(pool[idx]);
    }
    for i in (1..out.len()).rev() {
        let j = rng.next_usize(i + 1)?;
        out.swap(i, j);
    }
    out.truncate(length);
    String::from_utf8(out).ok()
}

fn capitalize_word(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

pub fn generate_passphrase(random: &[u8], opts: &PassphraseOptions) -> Option<String> {
    let words = &*DICEWARE_WORDS;
    if words.is_empty() {
        return None;
    }
    let word_count = opts.word_count.clamp(3, 8);
    let mut rng = ByteRng::new(random);
    let mut picked = Vec::with_capacity(word_count);
    for _ in 0..word_count {
        let idx = rng.next_usize(words.len())?;
        let word = words[idx];
        picked.push(if opts.capitalize { capitalize_word(word) } else { word.to_string() });
    }
    let mut phrase = picked.join(&opts.separator);
    if opts.include_number {
        let num = 10 + rng.next_usize(90)?;
        phrase.push_str(&opts.separator);
        phrase.push_str(&num.to_string());
    }
    Some(phrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn sample_entropy() -> Vec<u8> {
        (0..=255).cycle().take(512).collect()
    }

    #[test]
    fn diceware_wordlist_matches_old_echo_and_is_distinct() {
        assert_eq!(DICEWARE_WORDS.len(), 2027);
        let unique: HashSet<&str> = DICEWARE_WORDS.iter().copied().collect();
        assert_eq!(unique.len(), 2027);
    }

    #[test]
    fn password_guarantees_classes_and_respects_length_and_ambiguous_filter() {
        let bytes = sample_entropy();
        let opts = PasswordOptions::default();
        let pw = generate_password(&bytes, &opts).unwrap();
        assert_eq!(pw.len(), 16);
        assert!(pw.bytes().any(|b| UPPERCASE.contains(&b)));
        assert!(pw.bytes().any(|b| LOWERCASE.contains(&b)));
        assert!(pw.bytes().any(|b| NUMBERS.contains(&b)));
        assert!(pw.bytes().any(|b| SYMBOLS.contains(&b)));

        let readable = generate_password(&bytes, &PasswordOptions::from_preset(PassPreset::Readable)).unwrap();
        assert_eq!(readable.len(), 16);
        assert!(!readable.bytes().any(|b| AMBIGUOUS.contains(&b)));

        let pin = generate_password(&bytes, &PasswordOptions::from_preset(PassPreset::Pin)).unwrap();
        assert_eq!(pin.len(), 6);
        assert!(pin.bytes().all(|b| b.is_ascii_digit()));

        let clamped_low =
            generate_password(&bytes, &PasswordOptions { length: 1, ..PasswordOptions::default() }).unwrap();
        assert_eq!(clamped_low.len(), 4);
        let clamped_high =
            generate_password(&bytes, &PasswordOptions { length: 120, ..PasswordOptions::default() }).unwrap();
        assert_eq!(clamped_high.len(), 64);
    }

    #[test]
    fn password_fallback_when_all_classes_disabled_and_none_on_short_entropy() {
        let bytes = sample_entropy();
        let none_enabled = PasswordOptions {
            length: 12,
            uppercase: false,
            lowercase: false,
            numbers: false,
            symbols: false,
            no_ambiguous: false,
        };
        let pw = generate_password(&bytes, &none_enabled).unwrap();
        assert_eq!(pw.len(), 12);
        assert!(pw.bytes().all(|b| LOWERCASE.contains(&b) || NUMBERS.contains(&b)));

        assert_eq!(generate_password(&[1, 2], &PasswordOptions::default()), None);
        assert_eq!(generate_password(&[255; 16], &PasswordOptions::from_preset(PassPreset::Pin)), None);
    }

    #[test]
    fn passphrase_generates_words_with_separator_number_and_caps() {
        let bytes = sample_entropy();
        let phrase = generate_passphrase(&bytes, &PassphraseOptions::default()).unwrap();
        let parts: Vec<&str> = phrase.split('-').collect();
        assert_eq!(parts.len(), 5);
        for word in &parts[..4] {
            let first = word.chars().next().unwrap();
            assert!(first.is_ascii_uppercase());
            assert!(DICEWARE_WORDS.contains(&word.to_lowercase().as_str()));
        }
        let num: u32 = parts[4].parse().unwrap();
        assert!((10..=99).contains(&num));

        let plain = generate_passphrase(
            &bytes,
            &PassphraseOptions { word_count: 3, separator: "_".into(), include_number: false, capitalize: false },
        )
        .unwrap();
        let plain_parts: Vec<&str> = plain.split('_').collect();
        assert_eq!(plain_parts.len(), 3);
        assert!(plain_parts.iter().all(|w| DICEWARE_WORDS.contains(w)));

        assert_eq!(generate_passphrase(&[1, 2], &PassphraseOptions::default()), None);
    }
}
