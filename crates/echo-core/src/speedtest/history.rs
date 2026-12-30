//! The last results, in `speedtest.json`. No addresses: only the name of the network.

use super::{clean_colo, measure::MAX_MBPS, Link, Outcome};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

pub const FILE: &str = "speedtest.json";
pub const KEEP: usize = 10;
const NAME_CHARS: usize = 64;

/// One complete test: Mbit/s, ms, unix seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub at: i64,
    pub down: f64,
    pub up: f64,
    pub ping: Option<f64>,
    pub jitter: Option<f64>,
    pub colo: Option<String>,
    pub used: u64,
    pub network: String,
    pub proxy: bool,
    pub vpn: bool,
}

impl Entry {
    /// `None` unless both speeds were measured.
    pub fn new(outcome: &Outcome, link: &Link, vpn: bool, at: i64) -> Option<Entry> {
        let live = &outcome.live;
        let entry = Entry {
            at,
            down: live.down?,
            up: live.up?,
            ping: live.ping,
            jitter: live.jitter,
            colo: outcome.colo.clone(),
            used: live.used,
            network: link.name(),
            proxy: outcome.proxied,
            vpn,
        };
        entry.tidy()
    }

    /// The file may have been edited or come from another version.
    fn tidy(mut self) -> Option<Entry> {
        let speed = |v: f64| v.is_finite() && v > 0.0 && v <= MAX_MBPS;
        let time = |v: &f64| v.is_finite() && (0.0..60_000.0).contains(v);
        if !speed(self.down) || !speed(self.up) {
            return None;
        }
        self.ping = self.ping.filter(time);
        self.jitter = self.jitter.filter(time);
        self.colo = self.colo.as_deref().and_then(clean_colo);
        self.network = self.network.chars().filter(|c| !c.is_control()).take(NAME_CHARS).collect();
        Some(self)
    }
}

/// Newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub entries: Vec<Entry>,
}

impl History {
    /// A missing or broken file is an empty history.
    pub fn load(dir: &Path) -> History {
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
        // Entry by entry: a bad one does not take the others with it.
        let list: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
        let entries = list.into_iter().filter_map(|v| serde_json::from_value::<Entry>(v).ok()?.tidy());
        History { entries: entries.take(KEEP).collect() }
    }

    pub fn add(&mut self, entry: Entry) {
        self.entries.insert(0, entry);
        self.entries.truncate(KEEP);
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let path = dir.join(FILE);
        if self.entries.is_empty() {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let temp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&temp, serde_json::to_vec_pretty(&self.entries)?)?;
        std::fs::rename(temp, path)
    }
}

/// `28.12 14:05` local time.
pub fn when(unix: i64, tz_offset_secs: i64) -> String {
    let local = unix.saturating_add(tz_offset_secs);
    // Days to a civil date (Howard Hinnant's algorithm), March-based years.
    let z = local.div_euclid(86_400).clamp(-1_000_000, 10_000_000) + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{day:02}.{month:02} {}", crate::quota_view::clock(local, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speedtest::Live;

    fn dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-speed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entry(at: i64) -> Entry {
        Entry { at, down: 93.4, up: 41.0, ping: Some(12.0), network: "Home".into(), ..Entry::default() }
    }

    #[test]
    fn the_last_ten_are_kept_and_can_be_cleared() {
        let dir = dir("keep");
        let mut h = History::load(&dir);
        assert!(h.entries.is_empty());
        (0..13).for_each(|i| h.add(entry(i)));
        h.save(&dir).unwrap();
        let back = History::load(&dir);
        assert_eq!(back, h);
        assert_eq!((back.entries.len(), back.entries[0].at), (KEEP, 12));
        History::default().save(&dir).unwrap();
        assert!(!dir.join(FILE).exists() && History::load(&dir).entries.is_empty());
        History::default().save(&dir).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_file_shows_no_nonsense() {
        let dir = dir("broken");
        for text in ["", "{", "{\"a\":1}", "[1,null,\"x\"]", "[{\"down\":-5,\"up\":1}]", "[{\"down\":1e300,\"up\":1}]"]
        {
            std::fs::write(dir.join(FILE), text).unwrap();
            assert!(History::load(&dir).entries.is_empty(), "{text}");
        }
        let text = r#"[{"down":"fast"},{"down":9,"up":3,"ping":-4,"colo":"<x>","network":"a\u0007b"}]"#;
        std::fs::write(dir.join(FILE), text).unwrap();
        let h = History::load(&dir);
        assert_eq!(h.entries, [Entry { down: 9.0, up: 3.0, network: "ab".into(), ..Entry::default() }]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_complete_test_is_remembered() {
        let full = Live { down: Some(9.0), up: Some(3.0), used: 5, ..Live::default() };
        let of = |live| Entry::new(&Outcome { live, ..Outcome::default() }, &Link::Ethernet, true, 7);
        let e = of(full).unwrap();
        assert_eq!((e.at, e.used, e.vpn, e.proxy, e.network.as_str()), (7, 5, true, false, "Ethernet"));
        assert_eq!(of(Live { up: None, ..full }), None);
        assert_eq!(of(Live { up: Some(f64::NAN), ..full }), None);
        assert_eq!(of(Live { down: Some(0.0), ..full }), None);
    }

    #[test]
    fn dates_are_local() {
        assert_eq!(when(1_798_461_000, 7200), "28.12 14:30");
        assert_eq!(when(1_798_495_200, 7200), "29.12 00:00");
        assert_eq!(when(1_835_395_200, 0), "29.02 00:00");
        assert_eq!(when(1_835_481_600, 0), "01.03 00:00");
        when(i64::MAX, 7200);
        when(i64::MIN / 2, 0);
    }
}
