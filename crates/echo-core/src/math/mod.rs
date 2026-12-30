//! LaTeX subset for chat answers: finding formulas in markdown and parsing them into a tree.
//! Anything outside the subset is an error, so the view shows the source as code instead of a wrong formula.

mod parse;
mod scan;
mod symbols;

pub use parse::{parse, Align, Class, Node, Unsupported};
pub use scan::{scan, Span};

/// Formulas typical for chat answers, one `name|tex` per line (test fixture and `--render math`).
pub const CHAT_FORMULAS: &str = include_str!("chat_formulas.txt");

pub fn chat_formulas() -> impl Iterator<Item = (&'static str, &'static str)> {
    CHAT_FORMULAS.lines().filter_map(|l| l.split_once('|'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_chat_formulas_are_supported() {
        assert_eq!(chat_formulas().count(), 20);
        for (name, tex) in chat_formulas() {
            assert!(parse(tex).is_ok(), "{name}: {:?}", parse(tex));
        }
    }
}
