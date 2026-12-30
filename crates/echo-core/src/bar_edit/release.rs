//! What letting go of a widget (or a group) dragged from the bar does. Esc, a lost pointer
//! capture and a closing gallery never come here: they only cancel.

use super::edit::released_away;

/// Also what the drag aims at while the button is still down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Release {
    /// Lands on the bar, where the marker shows.
    #[default]
    OnBar,
    /// Onto a screen card of the gallery.
    Screen(usize),
    /// Away from the bar: taken off it.
    Remove,
    /// Away from the bar, but nothing held may be removed.
    Cancel,
}

/// The Echo pill is how Echo is reached: a drag holding only the pill removes nothing.
pub fn removable(ids: &[String]) -> bool {
    ids.iter().any(|id| id != "echo")
}

/// The pointer at `(x, y)` relative to a `w` by `h` bar, over the gallery's screen `card`.
pub fn release(x: f32, y: f32, w: f32, h: f32, card: Option<usize>, removable: bool) -> Release {
    match card {
        Some(screen) => Release::Screen(screen),
        None if !released_away(x, y, w, h) => Release::OnBar,
        None if removable => Release::Remove,
        None => Release::Cancel,
    }
}
