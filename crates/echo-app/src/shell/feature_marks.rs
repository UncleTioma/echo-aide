//! The seen list behind the "new" dots, shared by the bar, the gallery and
//! settings (all on the UI thread). Rules live in `echo_core::feature_marks`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use echo_core::{feature_marks as rules, settings_store};
use echo_ui::{Color, Rect, Ui};

pub use rules::Tone;

struct Store {
    /// `None` until the app starts: renders and tests write nothing.
    dir: Option<PathBuf>,
    seen: Vec<String>,
    version: &'static str,
}

thread_local! {
    static STORE: RefCell<Store> =
        const { RefCell::new(Store { dir: None, seen: Vec::new(), version: env!("CARGO_PKG_VERSION") }) };
}

pub fn init(dir: &Path) {
    let seen = settings_store::load(dir).0.seen_features;
    STORE.with_borrow_mut(|s| {
        s.dir = Some(dir.to_path_buf());
        s.seen = seen;
    });
}

/// Offline renders: show the dots as `version` would.
pub fn preview(version: &'static str) {
    STORE.with_borrow_mut(|s| s.version = version);
}

pub fn tone(id: &str) -> Option<Tone> {
    STORE.with_borrow(|s| rules::tone(id, &s.seen, s.version))
}

pub fn prefix_tone(prefix: &str) -> Option<Tone> {
    STORE.with_borrow(|s| rules::prefix_tone(prefix, &s.seen, s.version))
}

pub fn unseen(prefix: &str) -> Vec<&'static str> {
    STORE.with_borrow(|s| rules::unseen(prefix, &s.seen, s.version))
}

/// Changes whenever a dot goes away; for caches of painted pages.
pub fn generation() -> usize {
    STORE.with_borrow(|s| s.seen.len())
}

pub fn mark(ids: &[&str]) {
    STORE.with_borrow_mut(|s| {
        if !rules::mark_at(&mut s.seen, ids, s.version) {
            return;
        }
        if let Some(dir) = &s.dir {
            let saved = settings_store::update(dir, |settings| {
                rules::mark_at(&mut settings.seen_features, ids, s.version);
            });
            if let Err(e) = saved {
                echo_platform::warn!("cannot save seen features: {e}");
            }
        }
    });
}

/// An 8 px dot centred on `(x, y)`.
pub fn dot<A: Clone>(ui: &mut Ui<'_, A>, x: f32, y: f32, tone: Tone) {
    let color = match tone {
        Tone::New => Color::hex(0xf4_3f5e, 1.0),
        Tone::Updated => Color::hex(0x38_bdf8, 1.0),
    };
    ui.fill(Rect::new(x - 6.0, y - 6.0, 12.0, 12.0), 6.0, color.mul_alpha(0.35));
    ui.fill(Rect::new(x - 4.0, y - 4.0, 8.0, 8.0), 4.0, color);
}
