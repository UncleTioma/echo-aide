//! Chat window decisions: where it opens, how it grows, history groups and attachments.

use crate::screen_side::Rect;

pub const MAX_ATTACHMENTS: usize = 10;
pub const MAX_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;

/// Window rect inside the work area: next to `anchor` (the pill) or centred. Physical px.
pub fn placement(work: Rect, anchor: Option<(i32, i32)>, width: i32, height: i32, gap: i32) -> Rect {
    let (w, h) = (width.min(work.width()), height.min(work.height()));
    let (x, y) = match anchor {
        Some((ax, ay)) => {
            // Open away from the edge the pill is on.
            let y = if ay >= work.top + work.height() / 2 { work.bottom - h - gap } else { work.top + gap };
            (ax - w / 2, y)
        }
        None => (work.left + (work.width() - w) / 2, work.top + (work.height() - h) / 2),
    };
    let x = x.clamp(work.left, work.right - w);
    let y = y.clamp(work.top, work.bottom - h);
    Rect::new(x, y, x + w, y + h)
}

/// Logical size to open with: the saved one, or `default` when it is stale nonsense.
/// The screen's own limit is applied by [`placement`].
pub fn open_size(saved: Option<(i32, i32)>, min: (f32, f32), default: (f32, f32)) -> (f32, f32) {
    const MAX: f32 = 8192.0;
    saved
        .map(|(w, h)| (w as f32, h as f32))
        .filter(|(w, h)| (min.0..=MAX).contains(w) && (min.1..=MAX).contains(h))
        .unwrap_or(default)
}

/// Point of the window the grow motion starts from, in window px.
pub fn grow_origin(window: Rect, anchor: Option<(i32, i32)>) -> (f32, f32) {
    match anchor {
        Some((x, y)) => {
            ((x - window.left).clamp(0, window.width()) as f32, (y - window.top).clamp(0, window.height()) as f32)
        }
        None => (window.width() as f32 / 2.0, window.height() as f32 / 2.0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Favorites,
    Today,
    Yesterday,
    Earlier,
}

impl Group {
    /// English key for `tr`.
    pub fn title(self) -> &'static str {
        match self {
            Group::Favorites => "Favorites",
            Group::Today => "Today",
            Group::Yesterday => "Yesterday",
            Group::Earlier => "Earlier",
        }
    }
}

/// Sidebar group of a chat; times are UTC nanoseconds, `offset_secs` is the local zone.
pub fn history_group(favorite: bool, updated: i128, now: i128, offset_secs: i64) -> Group {
    if favorite {
        return Group::Favorites;
    }
    let day = |t: i128| (t / 1_000_000_000 + i128::from(offset_secs)).div_euclid(86_400);
    match day(now) - day(updated) {
        i128::MIN..=0 => Group::Today,
        1 => Group::Yesterday,
        _ => Group::Earlier,
    }
}

/// MIME type by extension; unknown files are sent as binary documents.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        "txt" | "md" | "csv" | "log" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "css" | "js" | "ts"
        | "tsx" | "rs" | "go" | "py" | "c" | "h" | "cpp" | "cs" | "java" | "sh" | "ps1" | "sql" | "ini" => "text/plain",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Duplicate,
    TooMany,
    TooLarge,
}

/// Whether a dropped file may join the `current` chips (paths).
pub fn accept_attachment(current: &[&str], path: &str, size: u64) -> Result<(), Reject> {
    if current.iter().any(|p| p.eq_ignore_ascii_case(path)) {
        Err(Reject::Duplicate)
    } else if current.len() >= MAX_ATTACHMENTS {
        Err(Reject::TooMany)
    } else if size > MAX_ATTACHMENT_BYTES {
        Err(Reject::TooLarge)
    } else {
        Ok(())
    }
}

pub fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = u32::from_be_bytes([0, b[0], b[1], b[2]]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };

    #[test]
    fn opens_next_to_the_pill_and_stays_inside() {
        let r = placement(WORK, Some((40, 1056)), 960, 680, 8);
        assert_eq!((r.left, r.bottom), (0, 1024));
        let r = placement(WORK, Some((960, 10)), 960, 680, 8);
        assert_eq!((r.left, r.top), (480, 8));
        let r = placement(WORK, None, 4000, 4000, 8);
        assert_eq!(r, WORK);
        assert_eq!(grow_origin(Rect::new(0, 344, 960, 1024), Some((40, 1056))), (40.0, 680.0));
        assert_eq!(grow_origin(Rect::new(0, 0, 100, 50), None), (50.0, 25.0));
    }

    #[test]
    fn opens_with_the_saved_size_unless_it_is_nonsense() {
        let open = |saved| open_size(saved, (480.0, 420.0), (976.0, 700.0));
        assert_eq!(open(Some((600, 820))), (600.0, 820.0));
        for bad in [None, Some((0, 0)), Some((479, 700)), Some((900, -5)), Some((i32::MAX, 700))] {
            assert_eq!(open(bad), (976.0, 700.0), "{bad:?}");
        }
        // A size from a larger monitor ends at this one's work area.
        let (w, h) = open(Some((2500, 1400)));
        assert_eq!(placement(WORK, None, w as i32, h as i32, 8), WORK);
    }

    #[test]
    fn groups_by_local_day() {
        let at = |secs: i64| i128::from(secs) * 1_000_000_000;
        let now = at(86_400 * 10 + 3600);
        assert_eq!(history_group(true, 0, now, 0), Group::Favorites);
        assert_eq!(history_group(false, at(86_400 * 10), now, 0), Group::Today);
        assert_eq!(history_group(false, at(86_400 * 10 - 60), now, 0), Group::Yesterday);
        // Two hours east, the same moment is already today.
        assert_eq!(history_group(false, at(86_400 * 10 - 60), now, 7200), Group::Today);
        assert_eq!(history_group(false, at(86_400 * 8), now, 0), Group::Earlier);
    }

    #[test]
    fn attachment_rules_and_encoding() {
        assert_eq!(accept_attachment(&["a.txt"], "A.TXT", 1), Err(Reject::Duplicate));
        assert_eq!(accept_attachment(&[""; 10], "b", 1), Err(Reject::TooMany));
        assert_eq!(accept_attachment(&[], "b", MAX_ATTACHMENT_BYTES + 1), Err(Reject::TooLarge));
        assert_eq!(accept_attachment(&[], "b", 5), Ok(()));
        assert_eq!(mime_for("A.PNG"), "image/png");
        assert_eq!(mime_for("main.rs"), "text/plain");
        for (input, out) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
            assert_eq!(base64(input.as_bytes()), out);
        }
    }
}
