//! Icons of search rows: the worker's bounded memory of what it found, and the pictures a window
//! holds. A row shows its glyph until its icon is here.

use std::collections::HashMap;
use std::sync::Arc;

use echo_core::spotlight::{Row, RowIcon};
use echo_core::system_tools;
use echo_gfx::Image;
use echo_platform::icons::{shell::ShellIcons, IconBitmap, IconService};
use echo_ui::ImageId;

/// More answers than a list shows, so the last few queries need no loading.
const REMEMBERED: usize = 64;
/// A window forgets the pictures of earlier rows past this many.
const HELD: usize = 64;

/// The size in pixels and the theme icons are loaded for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub px: u32,
    pub dark: bool,
}

impl Look {
    /// For icons drawn `side` wide.
    pub fn new(side: f32, scale: f32, theme: &echo_ui::Theme) -> Look {
        Look { px: (side * scale).ceil() as u32, dark: theme.kind != echo_ui::ThemeKind::Light }
    }
}

pub type Loaded = Vec<(RowIcon, Arc<IconBitmap>)>;

/// The icons `rows` ask for, each once, in their order.
pub fn wanted(rows: &[Row]) -> Vec<RowIcon> {
    let mut out: Vec<RowIcon> = Vec::new();
    for icon in rows.iter().filter_map(|r| r.icon.as_ref()) {
        if !out.contains(icon) {
            out.push(icon.clone());
        }
    }
    out
}

pub fn load(service: &IconService, icon: &RowIcon, look: Look) -> Option<Arc<IconBitmap>> {
    let icons = ShellIcons { service, px: look.px, dark: look.dark };
    match icon {
        RowIcon::Tool(id) => icons.own(&system_tools::by_id(id)?.icon_file()?.to_string_lossy()),
        RowIcon::Own(target) => icons.own(target),
        RowIcon::Type(ext) => icons.of_type(ext),
        RowIcon::Folder => icons.folder(),
    }
}

/// What the worker found, the misses too: a broken icon is not tried again on every key.
#[derive(Default)]
pub struct Memory {
    look: Option<Look>,
    tick: u64,
    found: HashMap<RowIcon, (Option<Arc<IconBitmap>>, u64)>,
}

impl Memory {
    /// Splits the icons of `rows` into those known and those still to load.
    pub fn split(&mut self, rows: &[Row], look: Look) -> (Loaded, Vec<RowIcon>) {
        if self.look.replace(look) != Some(look) {
            self.found.clear();
        }
        let (mut known, mut missing) = (Vec::new(), Vec::new());
        for icon in wanted(rows) {
            self.tick += 1;
            match self.found.get_mut(&icon) {
                Some((bitmap, used)) => {
                    *used = self.tick;
                    known.extend(bitmap.clone().map(|b| (icon, b)));
                }
                None => missing.push(icon),
            }
        }
        (known, missing)
    }

    pub fn put(&mut self, icon: RowIcon, bitmap: Option<Arc<IconBitmap>>) {
        self.tick += 1;
        self.found.insert(icon, (bitmap, self.tick));
        while self.found.len() > REMEMBERED {
            let Some(oldest) = self.found.iter().min_by_key(|(_, v)| v.1).map(|(k, _)| k.clone()) else { break };
            self.found.remove(&oldest);
        }
    }

    pub fn clear(&mut self) {
        self.found = HashMap::new();
    }
}

/// Pictures of a window's rows. An id is never given to a second picture.
pub struct RowIcons {
    pub images: HashMap<ImageId, Image>,
    ids: HashMap<RowIcon, ImageId>,
    next: u32,
}

impl Default for RowIcons {
    fn default() -> Self {
        // Away from the ids of the chat's other pictures.
        RowIcons { images: HashMap::new(), ids: HashMap::new(), next: 0xa000_0000 }
    }
}

impl RowIcons {
    /// Takes the icons that are new; `rows` are the ones on show. True when something changed.
    pub fn add(&mut self, loaded: Loaded, rows: &[Row]) -> bool {
        let mut changed = false;
        for (icon, b) in loaded {
            if self.ids.contains_key(&icon) {
                continue;
            }
            let id = ImageId(self.next);
            self.next += 1;
            self.images.insert(id, Image::from_pbgra(b.width, b.height, b.bgra.clone()));
            self.ids.insert(icon, id);
            changed = true;
        }
        if self.ids.len() > HELD {
            let shown = wanted(rows);
            self.ids.retain(|icon, _| shown.contains(icon));
            let kept: Vec<ImageId> = self.ids.values().copied().collect();
            self.images.retain(|id, _| kept.contains(id));
        }
        changed
    }

    pub fn of(&self, row: &Row) -> Option<ImageId> {
        self.ids.get(row.icon.as_ref()?).copied()
    }

    /// Frees the pictures; the ids go on counting.
    pub fn clear(&mut self) {
        self.images = HashMap::new();
        self.ids = HashMap::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::spotlight::Intent;

    const LOOK: Look = Look { px: 24, dark: true };

    fn row(icon: Option<RowIcon>) -> Row {
        let intent = Intent::Copy(String::new());
        Row { title: String::new(), detail: String::new(), group: "Files", intent, path: None, icon }
    }
    fn kind(n: usize) -> RowIcon {
        RowIcon::Type(format!(".{n}"))
    }
    fn bitmap() -> Arc<IconBitmap> {
        Arc::new(IconBitmap { width: 2, height: 2, bgra: vec![255; 16] })
    }

    #[test]
    fn rows_of_one_type_ask_once() {
        let rows = [row(Some(kind(1))), row(None), row(Some(RowIcon::Folder)), row(Some(kind(1)))];
        assert_eq!(wanted(&rows), [kind(1), RowIcon::Folder]);
    }

    #[test]
    fn a_miss_is_remembered_until_the_look_changes_or_the_window_closes() {
        let mut memory = Memory::default();
        let rows = [row(Some(kind(1))), row(Some(kind(2)))];
        assert_eq!(memory.split(&rows, LOOK).1, [kind(1), kind(2)]);
        memory.put(kind(1), None);
        memory.put(kind(2), Some(bitmap()));
        let (known, missing) = memory.split(&rows, LOOK);
        assert_eq!((known.len(), missing.len()), (1, 0));
        assert_eq!(memory.split(&rows, Look { px: 48, ..LOOK }).1.len(), 2);
        memory.put(kind(1), None);
        memory.clear();
        assert_eq!(memory.split(&rows, Look { px: 48, ..LOOK }).1.len(), 2);
    }

    #[test]
    fn both_caches_stay_bounded_and_keep_what_is_used() {
        let (mut memory, mut icons) = (Memory::default(), RowIcons::default());
        let used = [row(Some(kind(0)))];
        memory.split(&used, LOOK);
        for n in 0..500 {
            memory.put(kind(n), Some(bitmap()));
            assert_eq!(memory.split(&used, LOOK).0.len(), 1);
            icons.add(vec![(kind(n), bitmap())], &used);
            assert!(icons.of(&used[0]).is_some());
        }
        assert_eq!(memory.found.len(), REMEMBERED);
        assert!(icons.images.len() <= HELD && icons.images.len() == icons.ids.len());
    }

    #[test]
    fn a_picture_on_show_is_not_replaced() {
        let mut icons = RowIcons::default();
        let rows = [row(Some(kind(1)))];
        assert!(icons.add(vec![(kind(1), bitmap())], &rows));
        let id = icons.of(&rows[0]);
        assert!(!icons.add(vec![(kind(1), bitmap())], &rows));
        assert_eq!(icons.of(&rows[0]), id);
        icons.clear();
        assert_eq!((icons.of(&rows[0]), icons.images.len()), (None, 0));
    }
}
