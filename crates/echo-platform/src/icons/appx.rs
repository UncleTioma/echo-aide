//! AppX/MSIX logos: read the manifest and pick the right asset file for size and theme. The
//! parsing and picking are pure and tested; only `resolve_logo` touches the package store.

use std::path::{Path, PathBuf};

/// Attributes of every tag named `name`, in order (lenient: a tolerant scanner, not an XML parser).
fn tags(xml: &str, name: &str) -> Vec<(usize, Vec<(String, String)>)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = xml[pos..].find('<') {
        let start = pos + i;
        let Some(end_rel) = xml[start..].find('>') else { break };
        let body = &xml[start + 1..start + end_rel];
        pos = start + end_rel + 1;
        let body = body.trim_end_matches('/').trim();
        let (tag, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        let local = tag.rsplit(':').next().unwrap_or(tag);
        if local.eq_ignore_ascii_case(name) {
            out.push((start, attrs(rest)));
        }
    }
    out
}

fn attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let ks = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = &s[ks..i];
        while i < b.len() && (b[i] == b'=' || b[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= b.len() || (b[i] != b'"' && b[i] != b'\'') {
            break;
        }
        let q = b[i];
        i += 1;
        let vs = i;
        while i < b.len() && b[i] != q {
            i += 1;
        }
        out.push((key.rsplit(':').next().unwrap_or(key).to_string(), s[vs..i.min(s.len())].to_string()));
        i += 1;
    }
    out
}

fn attr<'a>(a: &'a [(String, String)], name: &str) -> Option<&'a str> {
    a.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// Logo paths (relative to the package root) of the manifest application `app_id`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Logos {
    pub square44: Option<String>,
    pub square150: Option<String>,
    /// `<Properties><Logo>`: the Store listing logo, the last resort.
    pub package: Option<String>,
}

pub fn parse_manifest(xml: &str, app_id: &str) -> Logos {
    let mut logos = Logos::default();
    let apps = tags(xml, "Application");
    let visuals = tags(xml, "VisualElements");
    // The VisualElements that follows our Application tag and precedes the next one.
    let me = apps.iter().position(|(_, a)| attr(a, "Id").is_some_and(|i| i.eq_ignore_ascii_case(app_id)));
    let range = me.map(|i| (apps[i].0, apps.get(i + 1).map_or(usize::MAX, |n| n.0)));
    let ve =
        visuals.iter().find(|(pos, _)| range.is_none_or(|(lo, hi)| *pos > lo && *pos < hi)).or_else(|| visuals.first());
    if let Some((_, a)) = ve {
        logos.square44 = attr(a, "Square44x44Logo").map(str::to_string);
        logos.square150 = attr(a, "Square150x150Logo").map(str::to_string);
    }
    if let Some(i) = xml.find("<Logo>") {
        if let Some(j) = xml[i + 6..].find("</Logo>") {
            logos.package = Some(xml[i + 6..i + 6 + j].trim().to_string());
        }
    }
    logos
}

/// Qualifiers parsed from an asset file name such as `Logo.targetsize-48_altform-unplated.png`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Qualifiers {
    scale: Option<u32>,
    target_size: Option<u32>,
    unplated: bool,
    light_unplated: bool,
    theme_dark: bool,
    theme_light: bool,
    /// High-contrast or other variant we never want.
    reject: bool,
}

fn parse_qualifiers(rest: &str) -> Qualifiers {
    let mut q = Qualifiers::default();
    for t in rest.split(['_', '.']).filter(|t| !t.is_empty()) {
        let t = t.to_lowercase();
        if let Some(v) = t.strip_prefix("scale-") {
            q.scale = v.parse().ok();
        } else if let Some(v) = t.strip_prefix("targetsize-") {
            q.target_size = v.parse().ok();
        } else if t == "altform-unplated" {
            q.unplated = true;
        } else if t == "altform-lightunplated" {
            q.light_unplated = true;
        } else if t == "theme-dark" {
            q.theme_dark = true;
        } else if t == "theme-light" {
            q.theme_light = true;
        } else if (t.starts_with("contrast-") && t != "contrast-standard")
            || t.starts_with("altform-")
            || t.starts_with("device-family")
        {
            q.reject = true;
        }
    }
    q
}

/// Nominal size of the asset: `Square44x44Logo` → 44, else 44.
fn nominal_size(stem: &str) -> u32 {
    let digits: String = stem.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or(44)
}

/// Picks, among `files` (names in the directory of `base`, which is a manifest-relative path like
/// `Assets\Square44x44Logo.png`), the best file for `want_px` on a dark or light bar.
/// Larger-or-equal sizes win over smaller ones (we scale down, never up); unplated glyphs win over
/// plated tiles; the theme-matching form wins.
pub fn pick_asset(base: &str, files: &[String], want_px: u32, dark: bool) -> Option<String> {
    let base_name = base.rsplit(['\\', '/']).next().unwrap_or(base);
    let (stem, ext) = base_name.rsplit_once('.').unwrap_or((base_name, "png"));
    let nominal = nominal_size(stem);
    let mut best: Option<((u8, u8, u32), &String)> = None;
    for f in files {
        let Some((fstem_q, fext)) = f.rsplit_once('.') else { continue };
        if !fext.eq_ignore_ascii_case(ext) {
            continue;
        }
        // "Stem.qualifiers" where the stem is followed by '.', or the bare stem.
        let lower = fstem_q.to_lowercase();
        let rest = if lower == stem.to_lowercase() {
            ""
        } else if let Some(r) = lower.strip_prefix(&format!("{}.", stem.to_lowercase())) {
            r
        } else {
            continue;
        };
        let q = parse_qualifiers(rest);
        if q.reject || (dark && q.theme_light) || (!dark && q.theme_dark) {
            continue;
        }
        let size = match (q.target_size, q.scale) {
            (Some(t), _) => t,
            (None, Some(s)) => (nominal * s + 50) / 100,
            (None, None) => nominal,
        };
        // 0: big enough (smaller is better), 1: too small (bigger is better).
        let (class, dist) = if size >= want_px { (0u8, size - want_px) } else { (1u8, want_px - size) };
        // Form: the variant made for this bar theme, then the plain (plated) asset, then the
        // variant made for the other theme (glyph colour would clash with the bar).
        let matches_theme = (q.theme_dark && dark) || (q.theme_light && !dark);
        let form = if matches_theme || (dark && q.unplated) || (!dark && q.light_unplated) {
            0u8
        } else if !q.unplated && !q.light_unplated {
            1
        } else {
            2
        };
        // Big enough first, then form (an unplated 48 beats a plated 88), then the closest size.
        let rank = (class, form, dist);
        if best.as_ref().is_none_or(|(b, _)| rank < *b) {
            best = Some((rank, f));
        }
    }
    best.map(|(_, f)| f.clone())
}

/// Reads `AppxManifest.xml` of a package directory and returns the logo file for `app_id`.
pub fn logo_in_package(dir: &Path, app_id: &str, want_px: u32, dark: bool) -> Option<PathBuf> {
    let xml = std::fs::read_to_string(dir.join("AppxManifest.xml")).ok()?;
    let logos = parse_manifest(&xml, app_id);
    let rel = logos.square44.or(logos.square150).or(logos.package)?;
    let rel = rel.replace('/', "\\");
    let sub = Path::new(&rel).parent().map(Path::to_path_buf).unwrap_or_default();
    let folder = dir.join(&sub);
    let files: Vec<String> =
        std::fs::read_dir(&folder).ok()?.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    let name = pick_asset(&rel, &files, want_px, dark)?;
    Some(folder.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="x" xmlns:uap="y">
  <Properties><DisplayName>ms-resource:AppName</DisplayName><Logo>Assets\StoreLogo.png</Logo></Properties>
  <Applications>
    <Application Id="App" Executable="calc.exe">
      <uap:VisualElements DisplayName="x" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\CalculatorAppList.png" />
    </Application>
    <Application Id="Other">
      <uap:VisualElements Square44x44Logo='Assets\OtherList.png'/>
    </Application>
  </Applications>
</Package>"#;

    #[test]
    fn manifest_logo_per_application() {
        let a = parse_manifest(MANIFEST, "App");
        assert_eq!(a.square44.as_deref(), Some(r"Assets\CalculatorAppList.png"));
        assert_eq!(a.square150.as_deref(), Some(r"Assets\Square150x150Logo.png"));
        assert_eq!(a.package.as_deref(), Some(r"Assets\StoreLogo.png"));
        let o = parse_manifest(MANIFEST, "other");
        assert_eq!(o.square44.as_deref(), Some(r"Assets\OtherList.png"));
        assert_eq!(o.square150, None);
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_unplated_target_size_on_dark() {
        let f = names(&[
            "Logo.scale-100.png",
            "Logo.scale-200.png",
            "Logo.targetsize-16.png",
            "Logo.targetsize-48.png",
            "Logo.targetsize-48_altform-unplated.png",
            "Logo.targetsize-48_altform-lightunplated.png",
            "Logo.targetsize-256_altform-unplated.png",
        ]);
        let dark = pick_asset(r"Assets\Logo.png", &f, 48, true).unwrap();
        assert_eq!(dark, "Logo.targetsize-48_altform-unplated.png");
        let light = pick_asset(r"Assets\Logo.png", &f, 48, false).unwrap();
        assert_eq!(light, "Logo.targetsize-48_altform-lightunplated.png");
    }

    #[test]
    fn falls_back_to_scale_and_never_picks_high_contrast() {
        let f = names(&[
            "Square44x44Logo.scale-100.png",
            "Square44x44Logo.scale-200.png",
            "Square44x44Logo.scale-200_contrast-white.png",
            "Square44x44Logo.scale-400.png",
        ]);
        // 44 < 48, scale-200 (88) is the smallest that is big enough.
        assert_eq!(pick_asset("Assets/Square44x44Logo.png", &f, 48, true).unwrap(), "Square44x44Logo.scale-200.png");
        // Nothing big enough: the largest available.
        assert_eq!(pick_asset("Assets/Square44x44Logo.png", &f, 512, true).unwrap(), "Square44x44Logo.scale-400.png");
        // Exact 44.
        assert_eq!(pick_asset("Assets/Square44x44Logo.png", &f, 44, true).unwrap(), "Square44x44Logo.scale-100.png");
    }

    #[test]
    fn theme_qualifier_matches_bar_theme() {
        let f = names(&["L.scale-200_theme-dark.png", "L.scale-200_theme-light.png", "L.scale-200.png"]);
        assert_eq!(pick_asset("L.png", &f, 40, true).unwrap(), "L.scale-200_theme-dark.png");
        assert_eq!(pick_asset("L.png", &f, 40, false).unwrap(), "L.scale-200_theme-light.png");
    }

    #[test]
    fn plain_file_and_foreign_files() {
        let f = names(&["Other.png", "Logo.png", "Logo.txt", "LogoBig.png"]);
        assert_eq!(pick_asset("Logo.png", &f, 48, true).unwrap(), "Logo.png");
        assert_eq!(pick_asset("Logo.png", &names(&["Other.png"]), 48, true), None);
    }
}
