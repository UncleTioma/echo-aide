//! Keyboard hook state machine. Pure: the `WH_KEYBOARD_LL` thread feeds it
//! [`KeyEvent`]s and obeys the [`Decision`]; everything else runs elsewhere.
//!
//! Rules the machine keeps:
//! - a release goes where its press went (swallowed down => swallowed up);
//! - the Win key itself is always passed, so Win+E and friends work; a Win tap is
//!   recognised on release and answered by injecting a masking key *before* the
//!   real Win-up passes, which stops Start from opening;
//! - chords containing Win or Alt inject the same mask, otherwise the bare
//!   modifier release would open Start / the menu bar;
//! - injected events (ours or anybody's) are never interpreted.

use std::fmt;
use std::time::Duration;

pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
/// Unassigned key used to "touch" the keyboard between Win down and up.
pub const VK_MASK: u16 = 0xE8;

pub const MOD_WIN: u8 = 1;
pub const MOD_CTRL: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_SHIFT: u8 = 8;

/// Default Win-tap window.
pub const DEFAULT_TAP_MS: u32 = 400;

fn mod_bit(vk: u16) -> u8 {
    match vk {
        VK_LWIN | VK_RWIN => MOD_WIN,
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => MOD_CTRL,
        VK_MENU | VK_LMENU | VK_RMENU => MOD_ALT,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => MOD_SHIFT,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub vk: u16,
    pub down: bool,
    /// `LLKHF_INJECTED`: produced by `SendInput`, not by hardware.
    pub injected: bool,
    /// Hook timestamp in ms; wraps like a `DWORD`.
    pub time_ms: u32,
}

impl KeyEvent {
    pub fn down(vk: u16, time_ms: u32) -> Self {
        Self { vk, down: true, injected: false, time_ms }
    }
    pub fn up(vk: u16, time_ms: u32) -> Self {
        Self { vk, down: false, injected: false, time_ms }
    }
}

/// A key event for the platform to inject with `SendInput`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Synth {
    pub vk: u16,
    pub down: bool,
}

/// What the hook does with the real event. Synths are injected *before* a passed
/// event continues, and after the hook returned for a swallowed one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Pass,
    Swallow,
    SwallowAndInject(Vec<Synth>),
    PassAndInject(Vec<Synth>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    ToggleSpotlight,
    ToggleVoice,
    ToggleInput,
    ToggleClipboard,
    CancelVoice,
    Custom(u32),
}

/// `pressed == false` is only emitted for `hold` bindings (push-to-talk).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Emitted {
    pub action: Action,
    pub pressed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub decision: Decision,
    pub actions: Vec<Emitted>,
}

impl Outcome {
    fn pass() -> Self {
        Self { decision: Decision::Pass, actions: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub mods: u8,
    pub key: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Off,
    WinTap,
    Chord(Chord),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    UnknownKey(String),
    MissingKey,
    MultipleKeys,
    DuplicateModifier(String),
    /// A bare letter/digit would eat normal typing.
    NeedsModifier,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty binding"),
            Self::UnknownKey(k) => write!(f, "unknown key \"{k}\""),
            Self::MissingKey => write!(f, "binding has no key, only modifiers"),
            Self::MultipleKeys => write!(f, "binding has more than one non-modifier key"),
            Self::DuplicateModifier(m) => write!(f, "modifier \"{m}\" repeated"),
            Self::NeedsModifier => write!(f, "this key needs a modifier (Win, Ctrl, Alt or Shift)"),
        }
    }
}

impl std::error::Error for ParseError {}

const NAMED_KEYS: &[(&str, u16)] = &[
    ("Space", VK_SPACE),
    ("Enter", VK_RETURN),
    ("Tab", VK_TAB),
    ("Esc", VK_ESCAPE),
    ("Backspace", VK_BACK),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
];

fn key_from_name(t: &str) -> Option<u16> {
    let l = t.to_ascii_lowercase();
    if l.len() == 1 {
        let c = l.as_bytes()[0];
        if c.is_ascii_lowercase() {
            return Some(u16::from(c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(u16::from(c));
        }
    }
    if let Some(n) = l.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    match l.as_str() {
        "escape" => return Some(VK_ESCAPE),
        "return" => return Some(VK_RETURN),
        "del" => return Some(0x2E),
        "ins" => return Some(0x2D),
        "pgup" => return Some(0x21),
        "pgdn" => return Some(0x22),
        _ => {}
    }
    NAMED_KEYS.iter().find(|(n, _)| n.eq_ignore_ascii_case(&l)).map(|(_, v)| *v)
}

fn key_name(vk: u16) -> String {
    if let Some((n, _)) = NAMED_KEYS.iter().find(|(_, v)| *v == vk) {
        return (*n).to_string();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("0x{vk:02X}"),
    }
}

fn mod_from_name(t: &str) -> Option<u8> {
    match t.to_ascii_lowercase().as_str() {
        "win" | "windows" | "super" | "meta" | "cmd" => Some(MOD_WIN),
        "ctrl" | "control" => Some(MOD_CTRL),
        "alt" => Some(MOD_ALT),
        "shift" => Some(MOD_SHIFT),
        _ => None,
    }
}

impl Trigger {
    /// "Win+S", "Ctrl+Alt+K", "WinTap", "off". Case-insensitive.
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        let s = s.trim();
        if s.is_empty() {
            return Err(ParseError::Empty);
        }
        let flat = s.to_ascii_lowercase().replace([' ', '-', '_'], "");
        match flat.as_str() {
            "off" | "none" | "disabled" => return Ok(Self::Off),
            "wintap" => return Ok(Self::WinTap),
            _ => {}
        }
        let (mut mods, mut key) = (0u8, None);
        for tok in s.split('+').map(str::trim) {
            if tok.is_empty() {
                return Err(ParseError::UnknownKey(String::new()));
            }
            if let Some(bit) = mod_from_name(tok) {
                if mods & bit != 0 {
                    return Err(ParseError::DuplicateModifier(tok.to_string()));
                }
                mods |= bit;
            } else if let Some(vk) = key_from_name(tok) {
                if key.replace(vk).is_some() {
                    return Err(ParseError::MultipleKeys);
                }
            } else {
                return Err(ParseError::UnknownKey(tok.to_string()));
            }
        }
        let key = key.ok_or(ParseError::MissingKey)?;
        if mods == 0 && !(0x70..=0x87).contains(&key) {
            return Err(ParseError::NeedsModifier);
        }
        Ok(Self::Chord(Chord { mods, key }))
    }
}

impl fmt::Display for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Off => write!(f, "off"),
            Self::WinTap => write!(f, "WinTap"),
            Self::Chord(c) => {
                for (bit, n) in [(MOD_WIN, "Win"), (MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")] {
                    if c.mods & bit != 0 {
                        write!(f, "{n}+")?;
                    }
                }
                write!(f, "{}", key_name(c.key))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub trigger: Trigger,
    pub action: Action,
    /// Push-to-talk: emit press at key-down and release when the chord breaks.
    pub hold: bool,
}

impl Binding {
    pub fn new(trigger: Trigger, action: Action) -> Self {
        Self { trigger, action, hold: false }
    }
    pub fn parse(spec: &str, action: Action) -> Result<Self, ParseError> {
        Ok(Self::new(Trigger::parse(spec)?, action))
    }
    pub fn held(mut self) -> Self {
        self.hold = true;
        self
    }
}

#[derive(Clone, Copy)]
struct Hold {
    vk: u16,
    mods: u8,
    action: Action,
}

pub struct KeyMachine {
    bindings: Vec<Binding>,
    tap_ms: u32,
    enabled: bool,
    held: Vec<u16>,
    swallowed: Vec<u16>,
    /// Win key that went down alone, with its timestamp.
    pending_tap: Option<(u16, u32)>,
    active_hold: Option<Hold>,
    /// A bare Esc is taken for this while set (voice mode is on).
    escape: Option<Action>,
}

fn mask() -> Vec<Synth> {
    vec![Synth { vk: VK_MASK, down: true }, Synth { vk: VK_MASK, down: false }]
}

impl KeyMachine {
    pub fn new(bindings: Vec<Binding>) -> Self {
        Self {
            bindings,
            tap_ms: DEFAULT_TAP_MS,
            enabled: true,
            held: Vec::new(),
            swallowed: Vec::new(),
            pending_tap: None,
            active_hold: None,
            escape: None,
        }
    }

    pub fn with_tap_threshold(mut self, ms: u32) -> Self {
        self.tap_ms = ms;
        self
    }

    /// Replaces the bindings; keeps the held-key bookkeeping so releases still match.
    pub fn set_bindings(&mut self, bindings: Vec<Binding>) {
        self.bindings = bindings;
    }

    pub fn set_escape(&mut self, action: Option<Action>) {
        self.escape = action;
    }

    /// `--try` mode passes everything. Toggling resets state; returns a release when a
    /// push-to-talk was active so the caller can stop recording.
    pub fn set_enabled(&mut self, on: bool) -> Vec<Emitted> {
        let out = self.reset();
        self.enabled = on;
        out
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Keys the machine believes are down (for comparing with the OS).
    pub fn held_keys(&self) -> &[u16] {
        &self.held
    }

    fn reset(&mut self) -> Vec<Emitted> {
        self.held.clear();
        self.swallowed.clear();
        self.pending_tap = None;
        self.active_hold.take().map(|h| vec![Emitted { action: h.action, pressed: false }]).unwrap_or_default()
    }

    /// Drops keys we think are down but the OS says are up (key-ups lost behind the lock
    /// screen or a UAC prompt). Returns releases for a push-to-talk that broke.
    pub fn resync(&mut self, real_down: &dyn Fn(u16) -> bool) -> Vec<Emitted> {
        let stale: Vec<u16> = self.held.iter().copied().filter(|v| !real_down(*v)).collect();
        let mut out = Vec::new();
        for vk in stale {
            self.held.retain(|k| *k != vk);
            self.swallowed.retain(|k| *k != vk);
            if self.pending_tap.is_some_and(|(k, _)| k == vk) {
                self.pending_tap = None;
            }
            self.release_hold(vk, &mut out);
        }
        out
    }

    fn release_hold(&mut self, vk: u16, out: &mut Vec<Emitted>) {
        if let Some(h) = self.active_hold {
            if h.vk == vk || mod_bit(vk) & h.mods != 0 {
                out.push(Emitted { action: h.action, pressed: false });
                self.active_hold = None;
            }
        }
    }

    fn mods(&self) -> u8 {
        self.held.iter().fold(0, |m, v| m | mod_bit(*v))
    }

    pub fn handle(&mut self, ev: KeyEvent) -> Outcome {
        if !self.enabled || ev.injected {
            return Outcome::pass();
        }
        if ev.down {
            self.on_down(ev)
        } else {
            self.on_up(ev)
        }
    }

    fn on_down(&mut self, ev: KeyEvent) -> Outcome {
        let vk = ev.vk;
        if self.held.contains(&vk) {
            // Auto-repeat follows its first press.
            let decision = if self.swallowed.contains(&vk) { Decision::Swallow } else { Decision::Pass };
            return Outcome { decision, actions: Vec::new() };
        }
        let alone = self.held.is_empty();
        self.held.push(vk);
        let bit = mod_bit(vk);
        let tap_bound = self.bindings.iter().any(|b| b.trigger == Trigger::WinTap);
        self.pending_tap = if bit == MOD_WIN && alone && tap_bound { Some((vk, ev.time_ms)) } else { None };
        if bit != 0 {
            return Outcome::pass();
        }
        let mods = self.mods();
        if let Some(action) = self.escape.filter(|_| vk == VK_ESCAPE && mods == 0) {
            self.swallowed.push(vk);
            return Outcome { decision: Decision::Swallow, actions: vec![Emitted { action, pressed: true }] };
        }
        let hit = self.bindings.iter().find(|b| b.trigger == Trigger::Chord(Chord { mods, key: vk })).cloned();
        let Some(b) = hit else { return Outcome::pass() };
        self.swallowed.push(vk);
        if b.hold {
            self.active_hold = Some(Hold { vk, mods, action: b.action });
        }
        let decision =
            if mods & (MOD_WIN | MOD_ALT) != 0 { Decision::SwallowAndInject(mask()) } else { Decision::Swallow };
        Outcome { decision, actions: vec![Emitted { action: b.action, pressed: true }] }
    }

    fn on_up(&mut self, ev: KeyEvent) -> Outcome {
        let vk = ev.vk;
        let was_held = self.held.contains(&vk);
        self.held.retain(|k| *k != vk);
        let was_swallowed = self.swallowed.contains(&vk);
        self.swallowed.retain(|k| *k != vk);
        let mut actions = Vec::new();
        self.release_hold(vk, &mut actions);
        if was_swallowed {
            return Outcome { decision: Decision::Swallow, actions };
        }
        let tap = self.pending_tap.take_if(|(k, _)| *k == vk && was_held);
        if let Some((_, t0)) = tap {
            if ev.time_ms.wrapping_sub(t0) <= self.tap_ms {
                if let Some(b) = self.bindings.iter().find(|b| b.trigger == Trigger::WinTap) {
                    actions.push(Emitted { action: b.action, pressed: true });
                    return Outcome { decision: Decision::PassAndInject(mask()), actions };
                }
            }
        }
        Outcome { decision: Decision::Pass, actions }
    }
}

const MOD_VKS: [(u16, u16); 11] = [
    (VK_LWIN, 1 << 0),
    (VK_RWIN, 1 << 1),
    (VK_CONTROL, 1 << 2),
    (VK_LCONTROL, 1 << 3),
    (VK_RCONTROL, 1 << 4),
    (VK_MENU, 1 << 5),
    (VK_LMENU, 1 << 6),
    (VK_RMENU, 1 << 7),
    (VK_SHIFT, 1 << 8),
    (VK_LSHIFT, 1 << 9),
    (VK_RSHIFT, 1 << 10),
];

fn mod_vk_bit(vk: u16) -> Option<u16> {
    MOD_VKS.iter().find(|(k, _)| *k == vk).map(|(_, bit)| *bit)
}

fn mods_from_mask(mask: u16) -> u8 {
    let mut mods = 0u8;
    if mask & ((1 << 0) | (1 << 1)) != 0 {
        mods |= MOD_WIN;
    }
    if mask & ((1 << 2) | (1 << 3) | (1 << 4)) != 0 {
        mods |= MOD_CTRL;
    }
    if mask & ((1 << 5) | (1 << 6) | (1 << 7)) != 0 {
        mods |= MOD_ALT;
    }
    if mask & ((1 << 8) | (1 << 9) | (1 << 10)) != 0 {
        mods |= MOD_SHIFT;
    }
    mods
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutSwitch {
    mods_mask: u16,
    dirty: bool,
    armed: bool,
}

impl LayoutSwitch {
    pub const fn new() -> Self {
        Self { mods_mask: 0, dirty: false, armed: false }
    }

    pub fn resync(&mut self, real_down: &dyn Fn(u16) -> bool) {
        if self.mods_mask == 0 {
            return;
        }
        for (vk, bit) in MOD_VKS {
            if self.mods_mask & bit != 0 && !real_down(vk) {
                self.mods_mask &= !bit;
            }
        }
        if self.mods_mask == 0 {
            self.dirty = false;
            self.armed = false;
        } else {
            let mods = mods_from_mask(self.mods_mask);
            if mods != (MOD_ALT | MOD_SHIFT) && mods != (MOD_CTRL | MOD_SHIFT) {
                self.armed = false;
            }
        }
    }

    pub fn handle(&mut self, ev: KeyEvent) -> bool {
        if ev.injected {
            return false;
        }
        if ev.down {
            if let Some(bit) = mod_vk_bit(ev.vk) {
                if self.mods_mask & bit != 0 {
                    return false;
                }
                self.mods_mask |= bit;
                let mods = mods_from_mask(self.mods_mask);
                if !self.dirty && (mods == (MOD_ALT | MOD_SHIFT) || mods == (MOD_CTRL | MOD_SHIFT)) {
                    self.armed = true;
                } else {
                    self.armed = false;
                    if mods != MOD_ALT && mods != MOD_CTRL && mods != MOD_SHIFT {
                        self.dirty = true;
                    }
                }
                return false;
            }
            let mods = mods_from_mask(self.mods_mask);
            let win_space = ev.vk == VK_SPACE && (mods & MOD_WIN != 0) && (mods & (MOD_CTRL | MOD_ALT) == 0);
            self.armed = false;
            if self.mods_mask != 0 {
                self.dirty = true;
            }
            win_space
        } else if let Some(bit) = mod_vk_bit(ev.vk) {
            if self.mods_mask & bit == 0 {
                return false;
            }
            self.mods_mask &= !bit;
            let trigger = self.armed && !self.dirty;
            self.armed = false;
            if self.mods_mask == 0 {
                self.dirty = false;
            }
            trigger
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutRefresh {
    armed: Option<(Duration, u8)>,
}

impl LayoutRefresh {
    pub const FIRST_DELAY: Duration = Duration::from_millis(50);
    pub const SECOND_DELAY: Duration = Duration::from_millis(250);
    pub const THIRD_DELAY: Duration = Duration::from_millis(800);
    const DELAYS: [Duration; 3] = [Self::FIRST_DELAY, Self::SECOND_DELAY, Self::THIRD_DELAY];

    pub const fn new() -> Self {
        Self { armed: None }
    }

    pub fn arm(&mut self, now: Duration) {
        self.armed = Some((now, 0));
    }

    pub fn poll(&mut self, now: Duration) -> bool {
        let Some((armed_at, idx)) = self.armed else {
            return false;
        };
        let Some(&delay) = Self::DELAYS.get(usize::from(idx)) else {
            self.armed = None;
            return false;
        };
        if now < armed_at.saturating_add(delay) {
            return false;
        }
        let mut next = usize::from(idx) + 1;
        while let Some(&d) = Self::DELAYS.get(next) {
            if now < armed_at.saturating_add(d) {
                break;
            }
            next += 1;
        }
        self.armed = if next < Self::DELAYS.len() { Some((armed_at, next as u8)) } else { None };
        true
    }

    pub fn next_wake(&self, now: Duration) -> Option<Duration> {
        let (armed_at, idx) = self.armed?;
        let delay = Self::DELAYS.get(usize::from(idx))?;
        Some(armed_at.saturating_add(*delay).saturating_sub(now))
    }
}
