//! One frame's input snapshot, filled by the host from window messages. Pointer in logical px.

use crate::geom::Point;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Left, Button::Middle, Button::Right];
    fn bit(self) -> u8 {
        match self {
            Button::Left => 1,
            Button::Middle => 2,
            Button::Right => 4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Tab,
    Enter,
    Space,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Char(char),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyPress {
    pub key: Key,
    pub mods: Mods,
}

impl KeyPress {
    pub fn plain(key: Key) -> KeyPress {
        KeyPress { key, mods: Mods::default() }
    }
    pub fn shift(key: Key) -> KeyPress {
        KeyPress { key, mods: Mods { shift: true, ..Mods::default() } }
    }
}

/// IME composition messages, forwarded by the host to the focused text field.
#[derive(Clone, PartialEq, Debug)]
pub enum Ime {
    /// Preedit text and the caret inside it (in chars).
    Update {
        text: String,
        cursor: usize,
    },
    Commit(String),
    Cancel,
}

#[derive(Clone, Default, Debug)]
pub struct Input {
    /// `None` when the pointer is outside the surface.
    pub pointer: Option<Point>,
    down: u8,
    pressed: u8,
    released: u8,
    /// Scroll since last frame (lines or px; the view decides).
    pub wheel: Point,
    pub keys: Vec<KeyPress>,
    /// Modifiers held now, for shift-click.
    pub mods: Mods,
    /// Typed characters (`WM_CHAR`) without control codes.
    pub text: String,
    /// Clipboard text, filled by the host on a paste request.
    pub paste: Option<String>,
    pub ime: Vec<Ime>,
    /// Monotonic milliseconds; drives tooltip delays and scroll inertia.
    pub time_ms: u64,
}

impl Input {
    pub fn at(p: Point) -> Input {
        Input { pointer: Some(p), ..Input::default() }
    }
    pub fn with_pointer(mut self, p: Option<Point>) -> Input {
        self.pointer = p;
        self
    }
    /// Button went down this frame (it is also down).
    pub fn press(mut self, b: Button) -> Input {
        self.down |= b.bit();
        self.pressed |= b.bit();
        self
    }
    /// Button went up this frame.
    pub fn release(mut self, b: Button) -> Input {
        self.down &= !b.bit();
        self.released |= b.bit();
        self
    }
    /// Button stays down (no edge).
    pub fn hold(mut self, b: Button) -> Input {
        self.down |= b.bit();
        self
    }
    pub fn with_key(mut self, k: KeyPress) -> Input {
        self.keys.push(k);
        self
    }
    pub fn with_text(mut self, t: &str) -> Input {
        self.text.push_str(t);
        self
    }
    pub fn with_paste(mut self, t: &str) -> Input {
        self.paste = Some(t.to_string());
        self
    }
    pub fn with_ime(mut self, i: Ime) -> Input {
        self.ime.push(i);
        self
    }
    pub fn at_time(mut self, ms: u64) -> Input {
        self.time_ms = ms;
        self
    }
    pub fn with_wheel(mut self, dx: f32, dy: f32) -> Input {
        self.wheel = Point::new(dx, dy);
        self
    }
    pub fn is_down(&self, b: Button) -> bool {
        self.down & b.bit() != 0
    }
    pub fn pressed(&self, b: Button) -> bool {
        self.pressed & b.bit() != 0
    }
    pub fn released(&self, b: Button) -> bool {
        self.released & b.bit() != 0
    }
}
