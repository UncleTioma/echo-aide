//! State of the bar's password popup. Generation itself is `widgets::password`.

use crate::widgets::password::{
    generate_passphrase, generate_password, PassMode, PassPreset, PassphraseOptions, PasswordOptions,
};

/// The current result plus the four shown under "Recently generated".
const HISTORY: usize = 5;
/// Separator value and its English label, in the order of the old select.
pub const SEPARATORS: [(&str, &str); 5] =
    [("-", "Hyphen (-)"), ("_", "Underscore (_)"), (".", "Dot (.)"), (" ", "Space ( )"), ("", "No separator")];
pub const LENGTH: (usize, usize) = (4, 64);
pub const WORDS: (usize, usize) = (3, 8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Upper,
    Lower,
    Digits,
    Symbols,
    Similar,
    Capitalize,
    Number,
}

#[derive(Clone, Debug, Default)]
pub struct PasswordPopup {
    pub mode: PassMode,
    pub pass: PasswordOptions,
    pub phrase: PassphraseOptions,
    pub current: String,
    pub copied: bool,
    pub history: Vec<String>,
}

impl PasswordPopup {
    /// Replaces the shown password; `random` should hold 256 bytes of system randomness.
    pub fn regenerate(&mut self, random: &[u8]) {
        let next = match self.mode {
            PassMode::Password => generate_password(random, &self.pass),
            PassMode::Passphrase => generate_passphrase(random, &self.phrase),
        };
        let Some(next) = next else { return };
        self.copied = false;
        self.history.retain(|h| h != &next);
        self.history.insert(0, next.clone());
        self.history.truncate(HISTORY);
        self.current = next;
    }

    pub fn preset(&mut self, preset: PassPreset) {
        self.mode = PassMode::Password;
        self.pass = PasswordOptions::from_preset(preset);
    }

    pub fn toggle(&mut self, what: Toggle) {
        let flag = match what {
            Toggle::Upper => &mut self.pass.uppercase,
            Toggle::Lower => &mut self.pass.lowercase,
            Toggle::Digits => &mut self.pass.numbers,
            Toggle::Symbols => &mut self.pass.symbols,
            Toggle::Similar => &mut self.pass.no_ambiguous,
            Toggle::Capitalize => &mut self.phrase.capitalize,
            Toggle::Number => &mut self.phrase.include_number,
        };
        *flag = !*flag;
    }

    /// The value of the visible slider: length or word count.
    pub fn amount(&self) -> usize {
        match self.mode {
            PassMode::Password => self.pass.length,
            PassMode::Passphrase => self.phrase.word_count,
        }
    }

    pub fn range(&self) -> (usize, usize) {
        match self.mode {
            PassMode::Password => LENGTH,
            PassMode::Passphrase => WORDS,
        }
    }

    /// Returns true when the value changed.
    pub fn set_amount(&mut self, value: usize) -> bool {
        let (min, max) = self.range();
        let value = value.clamp(min, max);
        let slot = match self.mode {
            PassMode::Password => &mut self.pass.length,
            PassMode::Passphrase => &mut self.phrase.word_count,
        };
        std::mem::replace(slot, value) != value
    }

    /// A drag at `frac` (0..1) of the slider track.
    pub fn slide(&mut self, frac: f32) -> bool {
        let (min, max) = self.range();
        self.set_amount(min + (frac.clamp(0.0, 1.0) * (max - min) as f32).round() as usize)
    }

    pub fn separator_label(&self) -> &'static str {
        SEPARATORS.iter().find(|s| s.0 == self.phrase.separator).map_or("Hyphen (-)", |s| s.1)
    }

    pub fn next_separator(&mut self) {
        let at = SEPARATORS.iter().position(|s| s.0 == self.phrase.separator).unwrap_or(0);
        self.phrase.separator = SEPARATORS[(at + 1) % SEPARATORS.len()].0.to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(seed: u8) -> Vec<u8> {
        (0..256).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect()
    }

    #[test]
    fn history_keeps_the_last_five_without_repeats() {
        let mut p = PasswordPopup::default();
        for seed in 0..8 {
            p.regenerate(&bytes(seed));
        }
        assert_eq!(p.history.len(), 5);
        assert_eq!(p.history[0], p.current);
        p.copied = true;
        p.regenerate(&bytes(7));
        assert_eq!((p.history.len(), p.copied), (5, false));
    }

    #[test]
    fn no_randomness_keeps_the_old_password() {
        let mut p = PasswordPopup::default();
        p.regenerate(&bytes(1));
        let before = p.current.clone();
        p.regenerate(&[]);
        assert_eq!(p.current, before);
    }

    #[test]
    fn slider_follows_the_mode() {
        let mut p = PasswordPopup::default();
        assert!(p.slide(0.0));
        assert_eq!(p.pass.length, 4);
        p.slide(2.0);
        assert_eq!(p.pass.length, 64);
        p.mode = PassMode::Passphrase;
        p.slide(1.0);
        assert_eq!((p.phrase.word_count, p.pass.length), (8, 64));
        assert!(!p.set_amount(20));
    }

    #[test]
    fn presets_toggles_and_separators() {
        let mut p = PasswordPopup { mode: PassMode::Passphrase, ..Default::default() };
        p.preset(PassPreset::Pin);
        assert_eq!((p.mode, p.pass.length, p.pass.uppercase), (PassMode::Password, 6, false));
        p.toggle(Toggle::Upper);
        assert!(p.pass.uppercase);
        for _ in 0..SEPARATORS.len() {
            p.next_separator();
        }
        assert_eq!((p.phrase.separator.as_str(), p.separator_label()), ("-", "Hyphen (-)"));
    }
}
