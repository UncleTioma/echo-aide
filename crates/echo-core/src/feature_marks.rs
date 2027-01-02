//! "New" dots on features (port of the Go app's `featureBadges.ts`): which
//! features carry one, for which versions, and what `seen_features` remembers.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    New,
    Updated,
}

struct Feature {
    id: &'static str,
    seen: &'static str,
    since: (u32, u32, u32),
    tone: Tone,
    /// Minor releases after `since` that still show the dot.
    lag: u32,
}

macro_rules! features {
    (@acc [] $($out:tt)*) => { &[$($out)*] };
    (@acc [$id:literal @ $seen:literal $minor:literal $patch:literal $tone:ident $lag:literal $(, $($rest:tt)*)?] $($out:tt)*) => {
        features!(@acc [$($($rest)*)?] $($out)* Feature { id: $id, seen: $seen, since: (0, $minor, $patch), tone: Tone::$tone, lag: $lag },)
    };
    (@acc [$id:literal $minor:literal $patch:literal $tone:ident $lag:literal $(, $($rest:tt)*)?] $($out:tt)*) => {
        features!(@acc [$($($rest)*)?] $($out)* Feature { id: $id, seen: $id, since: (0, $minor, $patch), tone: Tone::$tone, lag: $lag },)
    };
    ($($items:tt)*) => {
        features!(@acc [$($items)*])
    };
}

/// The old list without `companion:screen`: there is no screen tab here.
const FEATURES: &[Feature] = features![
    // 0.53
    "bar:downloads" 53 0 New 2,
    "bar:clock" @ "bar:clock@53" 53 0 Updated 2,
    "popup:calendar.connect" 53 0 New 2,
    "popup:calendar.new_event" 53 0 New 2,
    "bar:weather" @ "bar:weather@53" 53 0 Updated 2,
    "bar:music" @ "bar:music@53" 53 0 Updated 2,
    "bar:pinned" @ "bar:pinned@53" 53 0 Updated 2,
    "gallery:drag" 53 0 Updated 2,
    "settings:general.hub_player" 53 0 New 2,
    "hub:customize" 53 0 New 2,
    "hub:downloads" 53 0 New 2,
    "hub:rates" 53 0 New 2,
    // 0.52
    "bar:notifications" 52 0 New 2,
    "bar:filesearch" @ "bar:filesearch@52" 52 0 Updated 2,
    "bar:password" @ "bar:password@52" 52 0 Updated 2,
    "popup:password.history" 52 0 Updated 2,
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
    !seen.iter().any(|s| s == f.seen) && version_active(f.since, version, f.lag)
}

/// The dot of one feature, if it still has one.
pub fn tone(id: &str, seen: &[String], version: &str) -> Option<Tone> {
    FEATURES.iter().find(|f| f.id == id && active(f, seen, version)).map(|f| f.tone)
}

/// Strongest unseen dot under `prefix` (`New` wins over `Updated`).
pub fn prefix_tone(prefix: &str, seen: &[String], version: &str) -> Option<Tone> {
    let mut best = None;
    for f in FEATURES {
        if f.id.starts_with(prefix) && active(f, seen, version) {
            match f.tone {
                Tone::New => return Some(Tone::New),
                Tone::Updated => best = Some(Tone::Updated),
            }
        }
    }
    best
}

/// Features under `prefix` (`bar:`, `settings:general.`) that still have a dot.
pub fn unseen(prefix: &str, seen: &[String], version: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for f in FEATURES {
        if f.id.starts_with(prefix) && active(f, seen, version) && !out.contains(&f.id) {
            out.push(f.id);
        }
    }
    out
}

/// Remembers the listed features among `ids`; true if `seen` grew.
pub fn mark(seen: &mut Vec<String>, ids: &[&str]) -> bool {
    let before = seen.len();
    for id in ids {
        if let Some(f) = FEATURES.iter().find(|f| f.id == *id) {
            if !seen.iter().any(|s| s == f.seen) {
                seen.push(f.seen.to_string());
            }
        }
    }
    seen.len() != before
}

/// Remembers only revisions of `ids` active at `version`; true if `seen` grew.
pub fn mark_at(seen: &mut Vec<String>, ids: &[&str], version: &str) -> bool {
    let before = seen.len();
    for id in ids {
        for f in FEATURES {
            if f.id == *id && version_active(f.since, version, f.lag) && !seen.iter().any(|s| s == f.seen) {
                seen.push(f.seen.to_string());
            }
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
        for v in ["0.51.0", "0.52.0", "0.53.0"] {
            for id in unseen("bar:", &[], v) {
                assert!(crate::bar_edit::catalog::widget(id.trim_start_matches("bar:")).is_some(), "{v}: {id}");
            }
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

    #[test]
    fn revised_and_new_0_53_ids_show_even_after_old_ids_were_seen_and_clear_on_mark() {
        let mut seen: Vec<String> = FEATURES.iter().filter(|f| f.since.1 < 52).map(|f| f.id.to_string()).collect();

        let expected = [
            ("bar:downloads", Tone::New),
            ("bar:clock", Tone::Updated),
            ("popup:calendar.connect", Tone::New),
            ("popup:calendar.new_event", Tone::New),
            ("bar:weather", Tone::Updated),
            ("bar:music", Tone::Updated),
            ("bar:pinned", Tone::Updated),
            ("gallery:drag", Tone::Updated),
            ("settings:general.hub_player", Tone::New),
            ("hub:customize", Tone::New),
            ("hub:downloads", Tone::New),
            ("hub:rates", Tone::New),
            ("bar:notifications", Tone::New),
            ("bar:filesearch", Tone::Updated),
            ("bar:password", Tone::Updated),
            ("popup:password.history", Tone::Updated),
        ];

        for (id, want) in expected {
            assert_eq!(tone(id, &seen, "0.53.0"), Some(want), "{id} at 0.53.0");
        }
        assert_eq!(prefix_tone("bar:", &seen, "0.53.0"), Some(Tone::New));
        assert_eq!(prefix_tone("gallery:", &seen, "0.53.0"), Some(Tone::Updated));
        assert_eq!(tone("bar:downloads", &seen, "0.52.0"), None);
        assert_eq!(tone("bar:filesearch", &seen, "0.52.0"), Some(Tone::Updated));
        assert_eq!(tone("bar:filesearch", &seen, "0.55.0"), None);
        assert_eq!(tone("bar:weather", &seen, "0.55.0"), Some(Tone::Updated));
        assert_eq!(tone("bar:weather", &seen, "0.56.0"), None);

        assert!(mark_at(&mut seen, &["bar:weather", "hub:customize"], "0.53.0"));
        assert!(!mark_at(&mut seen, &["bar:weather", "hub:customize"], "0.53.0"));
        assert_eq!(tone("bar:weather", &seen, "0.53.0"), None);
        assert_eq!(tone("hub:customize", &seen, "0.53.0"), None);
        // Old seen entry stays intact for backwards compatibility.
        assert!(seen.iter().any(|s| s == "bar:weather"));
        assert!(seen.iter().any(|s| s == "bar:weather@53"));

        let all_bar = unseen("bar:", &seen, "0.53.0");
        assert!(!all_bar.is_empty());
        assert!(mark_at(&mut seen, &all_bar, "0.53.0"));
        assert!(unseen("bar:", &seen, "0.53.0").is_empty());
    }
}
