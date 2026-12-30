//! Golden snapshot tests: compare a rendered PNG with `<crate>/tests/golden/<name>.png`.
//!
//! * `UPDATE_GOLDEN=1 cargo test` writes the goldens instead of comparing.
//! * On a mismatch `<name>.actual.png` and `<name>.diff.png` go to `<target>/golden-diff/`
//!   (diff: the golden dimmed, differing pixels in red).
//! * Small per-channel differences (font rasteriser noise) and a small share of differing
//!   pixels are tolerated; see `Tolerance`.
use std::path::{Path, PathBuf};

use crate::image::{decode_rgba, encode_png};

#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    /// A pixel differs when any channel differs by more than this (0..255).
    pub channel: u8,
    /// Fraction of pixels allowed to differ (0..1).
    pub max_diff_ratio: f32,
}

impl Default for Tolerance {
    fn default() -> Self {
        Tolerance { channel: 6, max_diff_ratio: 0.002 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diff {
    pub differing: usize,
    pub total: usize,
    /// Largest per-channel difference seen.
    pub max_delta: u8,
}

impl Diff {
    pub fn ratio(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.differing as f32 / self.total as f32
        }
    }

    pub fn within(&self, tol: Tolerance) -> bool {
        self.ratio() <= tol.max_diff_ratio
    }
}

/// Compares two same-sized straight RGBA buffers. Fully transparent pixels are equal
/// whatever their colour.
pub fn compare_rgba(a: &[u8], b: &[u8], tol: Tolerance) -> (Diff, Vec<bool>) {
    let n = a.len().min(b.len()) / 4;
    let mut mask = vec![false; n];
    let mut diff = Diff { differing: 0, total: n, max_delta: 0 };
    for i in 0..n {
        let (pa, pb) = (&a[i * 4..i * 4 + 4], &b[i * 4..i * 4 + 4]);
        let both_clear = pa[3] == 0 && pb[3] == 0;
        let delta = if both_clear { 0 } else { (0..4).map(|c| pa[c].abs_diff(pb[c])).max().unwrap_or(0) };
        diff.max_delta = diff.max_delta.max(delta);
        if delta > tol.channel {
            mask[i] = true;
            diff.differing += 1;
        }
    }
    (diff, mask)
}

fn workspace_root(from: &Path) -> PathBuf {
    let mut dir = from;
    let mut found = from;
    while let Some(parent) = dir.parent() {
        if parent.join("Cargo.lock").exists() {
            found = parent;
        }
        dir = parent;
    }
    found.to_path_buf()
}

fn diff_dir(manifest: &Path) -> PathBuf {
    let root = workspace_root(manifest);
    let target = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(t) if Path::new(&t).is_absolute() => PathBuf::from(t),
        Some(t) => root.join(t),
        None => root.join("target"),
    };
    target.join("golden-diff")
}

pub fn assert_golden(name: &str, png: &[u8]) {
    assert_golden_with(name, png, Tolerance::default());
}

/// Panics when `png` differs from the golden beyond `tol`.
pub fn assert_golden_with(name: &str, png: &[u8], tol: Tolerance) {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("run through cargo test"));
    let golden = manifest.join("tests").join("golden").join(format!("{name}.png"));
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(golden.parent().expect("has parent")).expect("create golden dir");
        std::fs::write(&golden, png).expect("write golden");
        eprintln!("golden updated: {}", golden.display());
        return;
    }
    let out = diff_dir(&manifest);
    let write_actual = || {
        let _ = std::fs::create_dir_all(&out);
        let _ = std::fs::write(out.join(format!("{name}.actual.png")), png);
    };
    let Ok(expected_png) = std::fs::read(&golden) else {
        write_actual();
        panic!("golden `{name}` is missing ({}); run with UPDATE_GOLDEN=1 to create it", golden.display());
    };
    let (aw, ah, actual) = decode_rgba(png).expect("decode actual png");
    let (ew, eh, expected) = decode_rgba(&expected_png).expect("decode golden png");
    if (aw, ah) != (ew, eh) {
        write_actual();
        panic!("golden `{name}`: size {aw}x{ah} differs from golden {ew}x{eh}");
    }
    let (diff, mask) = compare_rgba(&actual, &expected, tol);
    if !diff.within(tol) {
        write_actual();
        let mut vis = Vec::with_capacity(expected.len());
        for (i, px) in expected.as_chunks::<4>().0.iter().enumerate() {
            // Premultiplied BGRA for the encoder: red where different, dimmed golden elsewhere.
            if mask[i] {
                vis.extend_from_slice(&[0, 0, 255, 255]);
            } else {
                let g = (px[0] as u32 + px[1] as u32 + px[2] as u32) / 3 / 2 + 64;
                let g = g as u8;
                vis.extend_from_slice(&[g, g, g, 255]);
            }
        }
        if let Ok(d) = encode_png(aw, ah, &vis) {
            let _ = std::fs::write(out.join(format!("{name}.diff.png")), d);
        }
        panic!(
            "golden `{name}`: {} of {} pixels differ ({:.3} % > {:.3} % allowed, max channel delta {}); see {}",
            diff.differing,
            diff.total,
            diff.ratio() * 100.0,
            tol.max_diff_ratio * 100.0,
            diff.max_delta,
            out.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(n: usize, v: [u8; 4]) -> Vec<u8> {
        v.iter().copied().cycle().take(n * 4).collect()
    }

    #[test]
    fn identical_is_clean() {
        let a = px(100, [10, 20, 30, 255]);
        let (d, _) = compare_rgba(&a, &a, Tolerance::default());
        assert_eq!(d.differing, 0);
        assert!(d.within(Tolerance::default()));
    }

    #[test]
    fn small_channel_noise_is_tolerated() {
        let a = px(100, [10, 20, 30, 255]);
        let b = px(100, [14, 20, 28, 255]);
        let (d, _) = compare_rgba(&a, &b, Tolerance { channel: 6, max_diff_ratio: 0.0 });
        assert_eq!(d.differing, 0);
        assert_eq!(d.max_delta, 4);
    }

    #[test]
    fn large_change_over_ratio_fails() {
        let a = px(100, [10, 20, 30, 255]);
        let mut b = a.clone();
        for i in 0..5 {
            b[i * 4] = 200;
        }
        let tol = Tolerance { channel: 6, max_diff_ratio: 0.02 };
        let (d, mask) = compare_rgba(&a, &b, tol);
        assert_eq!(d.differing, 5);
        assert_eq!(mask.iter().filter(|m| **m).count(), 5);
        assert!(!d.within(tol));
        assert!(d.within(Tolerance { channel: 6, max_diff_ratio: 0.05 }));
    }

    #[test]
    fn transparent_pixels_ignore_colour() {
        let a = px(10, [0, 0, 0, 0]);
        let b = px(10, [255, 0, 0, 0]);
        let (d, _) = compare_rgba(&a, &b, Tolerance::default());
        assert_eq!(d.differing, 0);
    }

    #[test]
    fn alpha_change_counts() {
        let a = px(10, [5, 5, 5, 255]);
        let b = px(10, [5, 5, 5, 200]);
        let (d, _) = compare_rgba(&a, &b, Tolerance::default());
        assert_eq!(d.differing, 10);
    }
}
