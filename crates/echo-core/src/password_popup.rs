//! State of the bar's password popup. Generation itself is `widgets::password`.

use crate::widgets::password::{
    generate_passphrase, generate_password, PassMode, PassPreset, PassphraseOptions, PasswordOptions,
};

/// Rows shown under "Recently generated".
pub const HISTORY_ROWS: usize = 4;
/// The current result plus the rows shown under "Recently generated".
const HISTORY: usize = HISTORY_ROWS + 1;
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
    sliding: bool,
}

impl PasswordPopup {
    /// Resets the options for a new opening while keeping recent passwords.
    /// Kept in memory only, never written to disk, gone when Echo exits.
    pub fn reopen(&mut self) {
        *self = Self { history: std::mem::take(&mut self.history), ..Default::default() };
    }

    /// Replaces the shown password; `random` should hold 256 bytes of system randomness.
    pub fn regenerate(&mut self, random: &[u8]) {
        self.generate(random, false);
    }

    /// Dragging the slider fires at every step; replace the drag's own entry so earlier ones survive.
    pub fn regenerate_sliding(&mut self, random: &[u8]) {
        self.generate(random, true);
    }

    /// Ends the drag run so later dragging keeps the copied password even after `copied` expires.
    pub fn mark_copied(&mut self) {
        self.copied = true;
        self.sliding = false;
    }

    fn generate(&mut self, random: &[u8], sliding: bool) {
        let next = match self.mode {
            PassMode::Password => generate_password(random, &self.pass),
            PassMode::Passphrase => generate_passphrase(random, &self.phrase),
        };
        let Some(next) = next else { return };
        let replace = sliding && self.sliding;
        self.sliding = sliding;
        self.copied = false;
        if replace && !self.history.is_empty() {
            self.history.remove(0);
        }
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
        let before = p.history.clone();
        p.regenerate(&[]);
        p.regenerate_sliding(&[]);
        assert_eq!((&p.current, &p.history), (&before[0], &before));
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

    #[test]
    fn reopen_keeps_history_and_resets_options() {
        let mut p = PasswordPopup { mode: PassMode::Passphrase, ..Default::default() };
        p.preset(PassPreset::Pin);
        p.regenerate(&bytes(1));
        p.regenerate_sliding(&bytes(2));
        p.copied = true;
        let prev = p.current.clone();
        let kept = p.history.clone();

        p.reopen();
        assert_eq!((p.mode, p.pass.length, p.copied, p.sliding), (PassMode::Password, 16, false, false));
        assert!(p.current.is_empty());
        assert_eq!(p.history, kept);

        p.regenerate(&bytes(3));
        assert_eq!((&p.history[0], &p.history[1]), (&p.current, &prev));
    }

    #[test]
    fn drag_adds_one_entry_and_keeps_earlier_ones() {
        let mut p = PasswordPopup::default();
        p.regenerate(&bytes(1));
        p.regenerate(&bytes(2));
        let earlier = p.history.clone();

        for step in 0..10 {
            p.pass.length = 8 + step;
            p.regenerate_sliding(&bytes(10 + step as u8));
        }

        assert_eq!((p.history.len(), &p.history[0], &p.history[1..]), (earlier.len() + 1, &p.current, &earlier[..]));
    }

    #[test]
    fn copied_password_during_drag_is_kept() {
        let mut p = PasswordPopup::default();
        p.regenerate(&bytes(1));
        p.pass.length = 10;
        p.regenerate_sliding(&bytes(2));
        p.pass.length = 12;
        p.regenerate_sliding(&bytes(3));
        let mid = p.current.clone();
        p.mark_copied();
        p.copied = false;

        p.pass.length = 14;
        p.regenerate_sliding(&bytes(4));
        p.pass.length = 16;
        p.regenerate_sliding(&bytes(5));

        assert!(!p.copied);
        assert_eq!((&p.history[0], &p.history[1]), (&p.current, &mid));
    }

    #[test]
    fn two_drags_with_regenerate_between_add_separate_entries() {
        let mut p = PasswordPopup::default();
        p.regenerate_sliding(&bytes(1));
        p.regenerate_sliding(&bytes(2));
        let drag1 = p.current.clone();

        p.regenerate(&bytes(3));
        let plain = p.current.clone();

        p.regenerate_sliding(&bytes(4));
        p.regenerate_sliding(&bytes(5));
        let drag2 = p.current.clone();

        assert_eq!(p.history, [drag2, plain, drag1]);
    }
}
