//! What a new copy does on the pill: whether it flies there, how long it stays, what wins over it.

use std::time::Duration;

use super::{Body, Entry, Kind};
use crate::pill::PillKind;

/// The card is on its way; the pill shows it when it lands.
pub const FLIGHT: Duration = Duration::from_millis(420);
/// After the pointer left.
const AFTER_HOVER: Duration = Duration::from_millis(1500);
/// The same thing reported again within this time is one copy.
const ONCE: Duration = Duration::from_secs(3);
/// A picture this soon after a screenshot key is that screenshot, whoever put it there.
const AFTER_KEY_MS: i64 = 3000;
/// The Snipping Tool's editor copies again after every stroke.
const EDITING_MS: i64 = 10 * 60_000;

/// The setting "Show what I copy on the pill".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    /// Screenshots and files.
    Files,
    Off,
}

impl Show {
    pub fn parse(setting: &str) -> Show {
        match setting {
            "off" => Show::Off,
            "files" => Show::Files,
            _ => Show::All,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Screenshot,
    Picture,
    Files,
    /// Texts, links and colours.
    Text,
}

impl What {
    pub fn of(kind: Kind, screenshot: bool) -> What {
        match kind {
            Kind::Image if screenshot => What::Screenshot,
            Kind::Image => What::Picture,
            Kind::Files => What::Files,
            _ => What::Text,
        }
    }

    /// How long it stays untouched.
    fn stays(self) -> Duration {
        Duration::from_secs(if self == What::Text { 2 } else { 6 })
    }
}

/// `exe` is the lower-case stem of the program that copied; `key_ago` the time since a screenshot key.
pub fn is_screenshot(exe: &str, key_ago: Option<i64>) -> bool {
    is_screenshot_program(exe) || key_ago.is_some_and(|ms| (0..=AFTER_KEY_MS).contains(&ms))
}

pub fn is_screenshot_program(exe: &str) -> bool {
    matches!(
        exe,
        "snippingtool"
            | "screenclippinghost"
            | "screensketch"
            | "sharex"
            | "greenshot"
            | "lightshot"
            | "flameshot"
            | "picpick"
            | "snagit32"
            | "snagiteditor"
    )
}

/// Whether a picture of the size `size` may be `old` drawn upon: the pictures decide then.
pub fn may_be_edited(old: &Entry, size: (u32, u32), source: &str, at: i64, key_at: i64) -> bool {
    let same = matches!(old.body, Body::Image { width, height } if (width, height) == size);
    same && !old.pinned && old.source == source && at - old.at <= EDITING_MS && key_at <= old.at
}

/// Whether most of two small pictures (4 bytes a pixel) is the same.
pub fn alike(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let same = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(b.iter()).all(|(a, b)| a.abs_diff(*b) <= 12));
    same.count() * 8 >= a.len()
}

/// Things that take the pill for themselves; the copy is in the history all the same.
pub fn gives_way(pill: PillKind) -> bool {
    !matches!(pill, PillKind::Idle | PillKind::Timer | PillKind::Update)
}

/// How things stand when something was copied.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    pub show: Show,
    /// Typing on the pill, or a state that wins.
    pub taken: bool,
    pub fullscreen: bool,
    /// The pill can be seen now.
    pub seen: bool,
    /// Windows animations are on.
    pub motion: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    Nothing,
    Show,
    Fly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub shelf: bool,
    pub id: u64,
    pub what: What,
    from: Duration,
    until: Duration,
    held: bool,
}

/// The one card on the pill.
#[derive(Debug, Default)]
pub struct Cards {
    card: Option<Card>,
    last: Option<(bool, u64, Duration)>,
}

impl Cards {
    /// `edited`: a newer version of what was copied before.
    pub fn arrive(&mut self, shelf: bool, id: u64, what: What, edited: bool, facts: Facts, now: Duration) -> Arrival {
        let again = self.last.is_some_and(|(s, i, at)| (s, i) == (shelf, id) && now.saturating_sub(at) < ONCE);
        self.last = Some((shelf, id, now));
        let wanted = match facts.show {
            Show::All => true,
            Show::Files => matches!(what, What::Screenshot | What::Files) || shelf,
            Show::Off => false,
        };
        if !wanted || facts.taken || facts.fullscreen {
            return Arrival::Nothing;
        }
        if again {
            return Arrival::Nothing;
        }
        let fly = facts.seen && facts.motion && !edited;
        let from = if fly { now + FLIGHT } else { now };
        self.card = Some(Card { shelf, id, what, from, until: from + what.stays(), held: false });
        if fly {
            Arrival::Fly
        } else {
            Arrival::Show
        }
    }

    /// The card, once it landed.
    pub fn shown(&self, now: Duration) -> Option<&Card> {
        self.card.as_ref().filter(|c| now >= c.from)
    }

    pub fn current(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    /// The pointer is on it, or it is being dragged: it stays.
    pub fn hold(&mut self, on: bool, now: Duration) {
        let Some(card) = &mut self.card else { return };
        if card.held && !on {
            card.until = card.until.max(now + AFTER_HOVER);
        }
        card.held = on;
    }

    pub fn end(&mut self) {
        self.card = None;
    }

    /// True when the card just went.
    pub fn expire(&mut self, now: Duration) -> bool {
        self.card.take_if(|c| !c.held && now >= c.until).is_some()
    }

    /// When something changes by itself.
    pub fn next(&self, now: Duration) -> Option<Duration> {
        let card = self.card.as_ref()?;
        if now < card.from {
            return Some(card.from);
        }
        (!card.held).then_some(card.until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: Facts = Facts { show: Show::All, taken: false, fullscreen: false, seen: true, motion: true };

    fn s(secs: f32) -> Duration {
        Duration::from_secs_f32(secs)
    }

    #[test]
    fn a_copy_flies_stays_for_its_time_and_goes() {
        let mut c = Cards::default();
        assert_eq!(c.arrive(false, 1, What::Screenshot, false, FREE, s(10.0)), Arrival::Fly);
        assert!(c.shown(s(10.1)).is_none(), "still in the air");
        assert_eq!(c.next(s(10.1)), Some(s(10.0) + FLIGHT));
        assert_eq!(c.shown(s(10.5)).map(|c| c.id), Some(1));
        assert!(!c.expire(s(16.0)));
        assert!(c.expire(s(16.5)) && c.current().is_none() && c.next(s(16.5)).is_none());
        c.arrive(false, 2, What::Text, false, FREE, s(20.0));
        assert!(c.expire(s(22.5)), "texts are shorter");
    }

    #[test]
    fn only_the_last_of_several_stays_and_a_repeat_does_not_fly_again() {
        let mut c = Cards::default();
        c.arrive(false, 1, What::Text, false, FREE, s(1.0));
        assert_eq!(c.arrive(false, 2, What::Text, false, FREE, s(1.2)), Arrival::Fly);
        assert_eq!(c.current().map(|c| c.id), Some(2));
        assert_eq!(c.arrive(false, 2, What::Text, false, FREE, s(1.4)), Arrival::Nothing);
        assert_eq!(c.arrive(false, 2, What::Text, false, FREE, s(9.0)), Arrival::Fly, "copied again later");
        // A stroke in the screenshot editor: a new picture in place, without a flight.
        assert_eq!(c.arrive(false, 3, What::Screenshot, true, FREE, s(10.0)), Arrival::Show);
        assert!(c.shown(s(10.0)).is_some());
    }

    #[test]
    fn other_things_on_the_pill_win() {
        let mut c = Cards::default();
        for facts in
            [Facts { taken: true, ..FREE }, Facts { fullscreen: true, ..FREE }, Facts { show: Show::Off, ..FREE }]
        {
            assert_eq!(c.arrive(false, 1, What::Files, false, facts, s(1.0)), Arrival::Nothing);
            assert!(c.current().is_none());
            c = Cards::default();
        }
        for (what, arrival) in
            [(What::Text, Arrival::Nothing), (What::Picture, Arrival::Nothing), (What::Files, Arrival::Fly)]
        {
            let facts = Facts { show: Show::Files, ..FREE };
            assert_eq!(Cards::default().arrive(false, 1, what, false, facts, s(1.0)), arrival, "{what:?}");
        }
        for facts in [Facts { seen: false, ..FREE }, Facts { motion: false, ..FREE }] {
            assert_eq!(Cards::default().arrive(false, 1, What::Files, false, facts, s(1.0)), Arrival::Show);
        }
        for kind in crate::pill::PRIORITY {
            let free = matches!(kind, PillKind::Idle | PillKind::Timer | PillKind::Update);
            assert_eq!(gives_way(kind), !free, "{kind:?}");
        }
    }

    #[test]
    fn the_pointer_holds_it() {
        let mut c = Cards::default();
        c.arrive(false, 1, What::Text, false, FREE, s(1.0));
        c.hold(true, s(2.0));
        assert!(!c.expire(s(60.0)) && c.next(s(60.0)).is_none(), "nothing ticks meanwhile");
        c.hold(false, s(60.0));
        assert!(!c.expire(s(61.0)));
        assert!(c.expire(s(61.5)));
    }

    #[test]
    fn screenshots_and_their_edits_are_told_apart() {
        assert!(is_screenshot("snippingtool", None) && is_screenshot("explorer", Some(500)));
        assert!(!is_screenshot("firefox", Some(60_000)) && !is_screenshot("firefox", None));
        let old = Entry {
            id: 1,
            body: Body::Image { width: 100, height: 50 },
            hash: 1,
            at: 1000,
            source: "Snipping Tool".into(),
            pinned: false,
            bytes: 0,
            rich: false,
        };
        let edited = |old: &Entry, size, at, key| may_be_edited(old, size, "Snipping Tool", at, key);
        assert!(edited(&old, (100, 50), 5000, 900));
        assert!(!edited(&old, (100, 50), 5000, 4000), "a new screenshot was asked for in between");
        assert!(!edited(&old, (100, 60), 5000, 900) && !edited(&old, (100, 50), 900_000, 900));
        assert!(!edited(&Entry { pinned: true, ..old.clone() }, (100, 50), 5000, 900), "a pinned one is kept");

        let white = vec![255u8; 400];
        let mut stroke = white.clone();
        stroke[..80].fill(0);
        assert!(alike(&white, &stroke));
        assert!(!alike(&white, &[0u8; 400]) && !alike(&white, &white[..200]) && !alike(&[], &[]));
    }
}
