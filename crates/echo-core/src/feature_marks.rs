//! "New" dots on features (port of the Go app's `featureBadges.ts`): which
//! features carry one, for which versions, and what `seen_features` remembers.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    New,
    Updated,
}

struct Feature {
    id: &'static str,
    since: (u32, u32, u32),
    tone: Tone,
    /// Minor releases after `since` that still show the dot.
    lag: u32,
}

macro_rules! features {
    ($($id:literal $minor:literal $patch:literal $tone:ident $lag:literal),* $(,)?) => {
        &[$(Feature { id: $id, since: (0, $minor, $patch), tone: Tone::$tone, lag: $lag }),*]
    };
}

/// The old list without `companion:screen`: there is no screen tab here.
const FEATURES: &[Feature] = features![
    "bar:notifications" 52 0 New 2,
    // 0.51, the first native version: what a user of 0.50 has not seen.
    "settings:general.bar_mode" 51 0 New 2,
    "settings:general.pill_volume" 51 0 New 2,
    "bar:quota_claude" 51 0 Updated 2,
    "bar:quota_chatgpt" 51 0 Updated 2,
    "bar:clipboard" 51 0 New 2,
    "bar:shelf" 51 0 New 2,
    "bar:speedtest" 51 0 New 2,
    "settings:general.clipboard_history" 51 0 New 2,
    "settings:general.shelf_remove" 51 0 New 2,
    // 0.45-0.50, the old app's list.
    "bar:cpu" 49 0 New 2,
    "bar:ram" 49 0 New 2,
    "bar:gpu" 49 0 New 2,
    "bar:network" 49 0 New 2,
    "bar:ping" 49 0 New 2,
    "bar:crypto" 49 0 New 2,
    "bar:currency" 49 0 Updated 2,
    "bar:timer" 49 0 Updated 2,
    "bar:weather" 49 0 Updated 2,
    "bar:recorder" 49 0 Updated 2,
    "bar:pinned" 49 0 Updated 2,
    "bar:news" 49 0 Updated 2,
    "bar:quick_settings" 49 0 Updated 2,
    "settings:general.currency_provider" 49 0 New 2,
    "settings:general.currency_pair" 49 0 New 2,
    "settings:general.crypto_pair" 49 0 New 2,
    "settings:general.news_language" 49 0 New 2,
    "settings:general.follow_windows_theme" 49 0 New 2,
    "settings:general.theme" 47 0 New 2,
    "bar:recycle_bin" 45 0 New 2,
    "bar:windows_theme" 45 0 New 2,
    "settings:ai.local_model_enabled" 45 0 New 2,
    "settings:general.language" 46 1 New 2,
    "settings:voice.stt_language" 46 1 New 2,
    "settings:ai.chat_history_limit" 46 2 New 3,
];

fn parse(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.trim().trim_start_matches(['v', 'V']).split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?;
    let digits = patch.find(|c: char| !c.is_ascii_digit()).unwrap_or(patch.len());
    Some((major, minor, patch[..digits].parse().ok()?))
}

/// The old rule, including the whole `x.0` line after the previous major.
fn version_active(since: (u32, u32, u32), current: &str, lag: u32) -> bool {
    let Some((major, minor, patch)) = parse(current) else { return true };
    if major != since.0 {
        return major == since.0 + 1 && minor == 0;
    }
    if minor == since.1 {
        return patch >= since.2;
    }
    minor > since.1 && minor - since.1 <= lag
}

fn active(f: &Feature, seen: &[String], version: &str) -> bool {
    !seen.iter().any(|s| s == f.id) && version_active(f.since, version, f.lag)
}

/// The dot of one feature, if it still has one.
pub fn tone(id: &str, seen: &[String], version: &str) -> Option<Tone> {
    FEATURES.iter().find(|f| f.id == id && active(f, seen, version)).map(|f| f.tone)
}

/// Features under `prefix` (`bar:`, `settings:general.`) that still have a dot.
pub fn unseen(prefix: &str, seen: &[String], version: &str) -> Vec<&'static str> {
    FEATURES.iter().filter(|f| f.id.starts_with(prefix) && active(f, seen, version)).map(|f| f.id).collect()
}

/// Remembers the listed features among `ids`; true if `seen` grew.
pub fn mark(seen: &mut Vec<String>, ids: &[&str]) -> bool {
    let before = seen.len();
    for id in ids {
        if FEATURES.iter().any(|f| f.id == *id) && !seen.iter().any(|s| s == id) {
            seen.push((*id).to_string());
        }
    }
    seen.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dot_lasts_two_minor_releases_and_the_next_major_line() {
        let at = |v| tone("bar:cpu", &[], v);
        assert_eq!(at("0.48.9"), None);
        assert_eq!(at("0.49.0"), Some(Tone::New));
        assert_eq!(at("v0.51.3-beta"), Some(Tone::New));
        assert_eq!(at("0.52.0"), None);
        assert_eq!(at("1.0.2"), Some(Tone::New));
        assert_eq!(at("1.1.0"), None);
        assert_eq!(at("2.0.0"), None);
        // The first builds are older than every entry.
        assert_eq!(at("0.1.0"), None);
    }

    #[test]
    fn the_native_version_marks_what_0_50_did_not_have() {
        for id in [
            "settings:general.bar_mode",
            "settings:general.pill_volume",
            "settings:general.clipboard_history",
            "settings:general.shelf_remove",
            "bar:quota_claude",
            "bar:clipboard",
            "bar:shelf",
        ] {
            assert_eq!(tone(id, &[], "0.50.0"), None, "{id}");
            assert!(tone(id, &[], "0.51.0").is_some(), "{id}");
            assert!(tone(id, &[], "0.53.0").is_some(), "{id}");
            assert_eq!(tone(id, &[], "0.54.0"), None, "{id}");
        }
        // Every dot belongs to a widget that exists, or it could never be cleared.
        for id in unseen("bar:", &[], "0.51.0") {
            assert!(crate::bar_edit::catalog::widget(id.trim_start_matches("bar:")).is_some(), "{id}");
        }
    }

    #[test]
    fn patch_and_longer_lag_count() {
        assert_eq!(tone("settings:general.language", &[], "0.46.0"), None);
        assert!(tone("settings:ai.chat_history_limit", &[], "0.49.0").is_some());
        assert!(tone("settings:general.language", &[], "0.49.0").is_none());
    }

    #[test]
    fn seeing_removes_the_dot_and_keeps_only_listed_ids() {
        let mut seen = vec!["old:entry".to_string()];
        let tab = unseen("settings:voice.", &seen, "1.0.0");
        assert_eq!(tab, ["settings:voice.stt_language"]);
        assert!(mark(&mut seen, &tab));
        assert!(!mark(&mut seen, &tab));
        assert!(!mark(&mut seen, &["bar:unknown"]));
        assert_eq!(seen, ["old:entry", "settings:voice.stt_language"]);
        assert!(unseen("settings:voice.", &seen, "1.0.0").is_empty());
        assert_eq!(tone("bar:currency", &seen, "1.0.0"), Some(Tone::Updated));
    }
}
