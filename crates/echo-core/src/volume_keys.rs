//! Taking over the volume keys, so the pill is the only indicator and Windows shows no
//! flyout. Pure: the keyboard hook asks [`Gate`] what to do, the app applies [`step`].

use crate::pill::PillInputs;

/// Percent points per press, as Windows.
pub const STEP: i32 = 2;
/// Presses waiting for the app before the keys go back to Windows (a stuck app must not eat them).
pub const MAX_PENDING: u32 = 16;
/// A second key-down later than this is a new press: its key-up was lost.
const REPEAT_WITHIN_MS: u32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeKey {
    Mute,
    Down,
    Up,
}

impl VolumeKey {
    /// `VK_VOLUME_MUTE`, `VK_VOLUME_DOWN`, `VK_VOLUME_UP`.
    pub fn from_vk(vk: u32) -> Option<Self> {
        match vk {
            0xAD => Some(Self::Mute),
            0xAE => Some(Self::Down),
            0xAF => Some(Self::Up),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Leave the key to Windows.
    Pass,
    /// Eat it and do nothing.
    Swallow,
    /// Eat it and change the volume.
    Act,
}

/// The decision is taken at key-down; repeats and the key-up follow it, so Windows never
/// sees half of a press.
#[derive(Debug, Default)]
pub struct Gate {
    /// Per key: (swallowed, time of the last key-down).
    held: [Option<(bool, u32)>; 3],
}

impl Gate {
    pub const fn new() -> Self {
        Self { held: [None; 3] }
    }

    pub fn handle(&mut self, key: VolumeKey, down: bool, allow: bool, time_ms: u32) -> Verdict {
        let slot = &mut self.held[key as usize];
        if !down {
            return match slot.take() {
                Some((true, _)) => Verdict::Swallow,
                _ => Verdict::Pass,
            };
        }
        let held = slot.filter(|(_, at)| time_ms.wrapping_sub(*at) <= REPEAT_WITHIN_MS);
        let swallow = held.map_or(allow, |(swallow, _)| swallow);
        *slot = Some((swallow, time_ms));
        match (swallow, held) {
            (false, _) => Verdict::Pass,
            // A held mute key must not flicker.
            (true, Some(_)) if key == VolumeKey::Mute => Verdict::Swallow,
            (true, _) => Verdict::Act,
        }
    }
}

/// New `(level 0..=1, muted)` after one press. Up and down unmute, as in Windows.
pub fn step(level: f32, muted: bool, key: VolumeKey) -> (f32, bool) {
    let delta = match key {
        VolumeKey::Mute => return (level, !muted),
        VolumeKey::Down => -STEP,
        VolumeKey::Up => STEP,
    };
    let percent = (level * 100.0).round() as i32;
    ((percent + delta).clamp(0, 100) as f32 / 100.0, false)
}

/// Nothing above the volume layer holds the pill, so a change would be seen.
pub fn pill_free_for_volume(i: &PillInputs) -> bool {
    i.error.is_none()
        && i.listening.is_none()
        && i.answering.is_none()
        && !i.speaking
        && !i.thinking
        && i.recording.is_none()
}

/// Below this the pill is compact: it has a level line but no number, DIPs.
pub const MIN_PILL_DIP: f32 = 100.0;

/// What the app knows when it says whether the hook may take the volume keys.
#[derive(Clone, Copy, Debug)]
pub struct Arm<'a> {
    pub setting: bool,
    /// There is an output device.
    pub device: bool,
    pub pill: &'a PillInputs,
    /// A window of ours lies over the pill.
    pub covered: bool,
    /// The pill's width in DIPs; `None` while no bar shows it.
    pub pill_dip: Option<f32>,
}

/// The keys are ours only while the pill would show the change.
pub fn arm(a: Arm<'_>) -> bool {
    a.setting && a.device && !a.covered && pill_free_for_volume(a.pill) && a.pill_dip.is_some_and(|w| w > MIN_PILL_DIP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pill::{pill_state, PillKind, Recording, Volume};
    use std::time::Duration;

    #[test]
    fn only_volume_keys_are_taken() {
        assert_eq!(VolumeKey::from_vk(0xAD), Some(VolumeKey::Mute));
        assert_eq!(VolumeKey::from_vk(0xAE), Some(VolumeKey::Down));
        assert_eq!(VolumeKey::from_vk(0xAF), Some(VolumeKey::Up));
        // Media keys: next, previous, stop, play/pause.
        for vk in 0xB0..=0xB3 {
            assert_eq!(VolumeKey::from_vk(vk), None);
        }
    }

    #[test]
    fn a_press_is_swallowed_or_passed_as_a_whole() {
        let mut g = Gate::new();
        assert_eq!(g.handle(VolumeKey::Up, true, true, 0), Verdict::Act);
        // Repeats follow the first down even if the pill got covered meanwhile.
        assert_eq!(g.handle(VolumeKey::Up, true, false, 500), Verdict::Act);
        assert_eq!(g.handle(VolumeKey::Up, false, false, 600), Verdict::Swallow);
        assert_eq!(g.handle(VolumeKey::Up, true, false, 700), Verdict::Pass);
        assert_eq!(g.handle(VolumeKey::Up, true, true, 800), Verdict::Pass);
        assert_eq!(g.handle(VolumeKey::Up, false, true, 900), Verdict::Pass);
    }

    #[test]
    fn held_mute_toggles_once_and_a_lost_key_up_heals() {
        let mut g = Gate::new();
        assert_eq!(g.handle(VolumeKey::Mute, true, true, 0), Verdict::Act);
        assert_eq!(g.handle(VolumeKey::Mute, true, true, 500), Verdict::Swallow);
        assert_eq!(g.handle(VolumeKey::Mute, true, false, 60_000), Verdict::Pass);
    }

    #[test]
    fn steps_by_two_points_and_clamps() {
        assert_eq!(step(0.5, false, VolumeKey::Up), (0.52, false));
        assert_eq!(step(0.5, false, VolumeKey::Down), (0.48, false));
        assert_eq!(step(0.99, false, VolumeKey::Up), (1.0, false));
        assert_eq!(step(0.01, false, VolumeKey::Down), (0.0, false));
        // The device reports 0.4999; that is 50 %.
        assert_eq!(step(0.4999, false, VolumeKey::Up), (0.52, false));
    }

    #[test]
    fn mute_toggles_and_a_step_unmutes() {
        assert_eq!(step(0.3, false, VolumeKey::Mute), (0.3, true));
        assert_eq!(step(0.3, true, VolumeKey::Mute), (0.3, false));
        assert_eq!(step(0.3, true, VolumeKey::Up), (0.32, false));
        assert_eq!(step(0.3, true, VolumeKey::Down), (0.28, false));
    }

    #[test]
    fn the_keys_are_taken_only_while_the_pill_shows_the_change() {
        let idle = PillInputs { update_available: true, ..PillInputs::default() };
        let shown = Arm { setting: true, device: true, pill: &idle, covered: false, pill_dip: Some(280.0) };
        assert!(arm(shown));
        // Still ours while the pill shows the previous press.
        let volume = Volume { value: 0.4, changed_at: Duration::ZERO };
        let after = PillInputs { volume: Some(volume), ..idle.clone() };
        assert!(arm(Arm { pill: &after, ..shown }));
        let listening = PillInputs { listening: Some(0.1), ..idle.clone() };
        for off in [
            Arm { setting: false, ..shown },
            Arm { device: false, ..shown },
            Arm { covered: true, ..shown },
            // Auto-hidden bar, fullscreen program.
            Arm { pill_dip: None, ..shown },
            // Vertical dock.
            Arm { pill_dip: Some(48.0), ..shown },
            Arm { pill: &listening, ..shown },
        ] {
            assert!(!arm(off), "{off:?}");
        }
    }

    #[test]
    fn free_pill_agrees_with_pill_state() {
        let volume = Some(Volume { value: 0.5, changed_at: Duration::ZERO });
        let free = PillInputs { volume, update_available: true, ..PillInputs::default() };
        let recording = Recording {
            started_at: Duration::ZERO,
            paused_at: None,
            paused_total: Duration::ZERO,
            mic: 0.0,
            system: 0.0,
        };
        let busy = [
            PillInputs { error: Some("e".into()), ..free.clone() },
            PillInputs { listening: Some(0.0), ..free.clone() },
            PillInputs { answering: Some("a".into()), ..free.clone() },
            PillInputs { speaking: true, ..free.clone() },
            PillInputs { thinking: true, ..free.clone() },
            PillInputs { recording: Some(recording), ..free.clone() },
        ];
        assert!(pill_free_for_volume(&free));
        assert_eq!(pill_state(&free, Duration::ZERO).kind(), PillKind::Volume);
        for i in busy {
            assert!(!pill_free_for_volume(&i));
            assert_ne!(pill_state(&i, Duration::ZERO).kind(), PillKind::Volume);
        }
    }
}
