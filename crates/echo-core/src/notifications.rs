use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

pub const OWN_AUMID: &str = "Echo.Aide";
pub const NUDGE_MARKER: &str = "echo-banner-refresh";
pub const MAX_NOTIFICATIONS: usize = 50;
pub const PILL_HOLD_MS: u64 = 6_000;
pub const PILL_BURST_MS: u64 = 3_500;
pub const PILL_BURST_THRESHOLD: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppNotification {
    pub id: u32,
    pub aumid: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredNotification {
    pub item: AppNotification,
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsNotification {
    pub id: u32,
    pub aumid: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub extra: usize,
}

pub fn is_own_aumid(aumid: &str) -> bool {
    aumid.trim().eq_ignore_ascii_case(OWN_AUMID)
}

pub fn is_nudge_notification(item: &AppNotification) -> bool {
    is_own_aumid(&item.aumid) && item.title.trim() == NUDGE_MARKER
}

/// `SHQueryUserNotificationState` values 1..=4 mean locked, busy, fullscreen D3D, or presentation mode.
pub fn should_pop_on_pill(user_state: i32) -> bool {
    !matches!(user_state, 1..=4)
}

pub fn format_age(created_at_ms: i64, now_ms: i64) -> String {
    let diff_secs = now_ms.saturating_sub(created_at_ms).max(0) / 1000;
    if diff_secs < 60 {
        return crate::i18n::tr("Just now").to_string();
    }
    let mins = diff_secs / 60;
    if mins < 60 {
        return crate::i18n::tr("{n} min ago").replace("{n}", &mins.to_string());
    }
    let hours = mins / 60;
    if hours < 24 {
        return crate::i18n::tr("{n} h ago").replace("{n}", &hours.to_string());
    }
    let days = hours / 24;
    crate::i18n::tr("{n} days ago").replace("{n}", &days.to_string())
}

pub struct NotificationStore {
    items: Vec<StoredNotification>,
    seen_ids: HashSet<u32>,
    dismissed_ids: HashSet<u32>,
    initialized: bool,
    cap: usize,
}

impl Default for NotificationStore {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationStore {
    pub fn new() -> Self {
        Self::with_cap(MAX_NOTIFICATIONS)
    }

    pub fn with_cap(cap: usize) -> Self {
        Self {
            items: Vec::new(),
            seen_ids: HashSet::new(),
            dismissed_ids: HashSet::new(),
            initialized: false,
            cap: cap.max(1),
        }
    }

    /// Replaces the stored snapshot with the latest notifications from Windows.
    /// The first read after start populates the bell list without popping any banners on the pill.
    /// Subsequent reads return newly arrived notifications oldest-first for sequential pill display.
    pub fn sync(&mut self, incoming: Vec<AppNotification>) -> Vec<AppNotification> {
        let mut by_id: Vec<AppNotification> = Vec::with_capacity(incoming.len());
        let mut dedup = HashSet::new();
        for item in incoming {
            if is_nudge_notification(&item) || !dedup.insert(item.id) {
                continue;
            }
            by_id.push(item);
        }

        let current_ids: HashSet<u32> = by_id.iter().map(|n| n.id).collect();
        self.dismissed_ids.retain(|id| current_ids.contains(id));

        by_id.retain(|n| !self.dismissed_ids.contains(&n.id));
        by_id.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then_with(|| b.id.cmp(&a.id)));
        by_id.truncate(self.cap);

        if !self.initialized {
            self.initialized = true;
            self.seen_ids = current_ids;
            self.items = by_id.into_iter().map(|item| StoredNotification { item, unread: false }).collect();
            return Vec::new();
        }

        let prev_unread: HashSet<u32> = self.items.iter().filter(|s| s.unread).map(|s| s.item.id).collect();
        let mut arrived = Vec::new();
        let mut next_items = Vec::with_capacity(by_id.len());
        for item in by_id {
            let is_new = !self.seen_ids.contains(&item.id);
            let unread = is_new || prev_unread.contains(&item.id);
            if is_new && !is_own_aumid(&item.aumid) {
                arrived.push(item.clone());
            }
            next_items.push(StoredNotification { item, unread });
        }

        self.seen_ids.extend(current_ids);
        self.items = next_items;
        // Present simultaneous arrivals on the pill in chronological order.
        arrived.reverse();
        arrived
    }

    pub fn items(&self) -> &[StoredNotification] {
        &self.items
    }

    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|s| s.unread).count()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn mark_all_read(&mut self) {
        for item in &mut self.items {
            item.unread = false;
        }
    }

    pub fn remove(&mut self, id: u32) -> Option<StoredNotification> {
        self.dismissed_ids.insert(id);
        let pos = self.items.iter().position(|s| s.item.id == id)?;
        Some(self.items.remove(pos))
    }

    pub fn clear(&mut self) -> Vec<u32> {
        let mut ids = Vec::with_capacity(self.items.len());
        for item in self.items.drain(..) {
            self.dismissed_ids.insert(item.item.id);
            ids.push(item.item.id);
        }
        ids
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActivePill {
    item: AppNotification,
    remaining: Duration,
}

#[derive(Default)]
pub struct PillQueue {
    current: Option<ActivePill>,
    waiting: VecDeque<AppNotification>,
    held: bool,
    last_now: Option<Duration>,
}

impl PillQueue {
    pub fn push(&mut self, items: Vec<AppNotification>, now: Duration) {
        self.advance_to(now);
        for item in items {
            if is_own_aumid(&item.aumid) || is_nudge_notification(&item) {
                continue;
            }
            if self.current.as_ref().is_some_and(|c| c.item.id == item.id)
                || self.waiting.iter().any(|w| w.id == item.id)
            {
                continue;
            }
            if self.waiting.len() < MAX_NOTIFICATIONS {
                self.waiting.push_back(item);
            }
        }
        if self.current.is_none() {
            self.promote_next();
        } else if !self.waiting.is_empty() {
            if let Some(cur) = self.current.as_mut() {
                let burst = Duration::from_millis(PILL_BURST_MS);
                if cur.remaining > burst {
                    cur.remaining = burst;
                }
            }
        }
    }

    pub fn set_held(&mut self, held: bool, now: Duration) {
        self.advance_to(now);
        self.held = held;
    }

    pub fn advance_to(&mut self, now: Duration) {
        let mut dt = self.last_now.map_or(Duration::ZERO, |prev| now.saturating_sub(prev));
        self.last_now = Some(now);
        while !self.held {
            let Some(cur) = self.current.as_mut() else {
                break;
            };
            if dt < cur.remaining {
                cur.remaining -= dt;
                break;
            }
            dt -= cur.remaining;
            self.current = None;
            self.promote_next();
        }
    }

    pub fn dismiss_current(&mut self, now: Duration) {
        self.advance_to(now);
        self.current = None;
        self.promote_next();
    }

    pub fn remove_id(&mut self, id: u32, now: Duration) {
        self.advance_to(now);
        self.waiting.retain(|n| n.id != id);
        if self.current.as_ref().is_some_and(|c| c.item.id == id) {
            self.current = None;
            self.promote_next();
        }
    }

    pub fn clear(&mut self) {
        self.current = None;
        self.waiting.clear();
        self.held = false;
    }

    pub fn current(&self) -> Option<&AppNotification> {
        self.current.as_ref().map(|c| &c.item)
    }

    pub fn waiting_len(&self) -> usize {
        self.waiting.len()
    }

    pub fn view(&self) -> Option<WindowsNotification> {
        let cur = self.current.as_ref()?;
        Some(WindowsNotification {
            id: cur.item.id,
            aumid: cur.item.aumid.clone(),
            app_name: cur.item.app_name.clone(),
            title: cur.item.title.clone(),
            body: cur.item.body.clone(),
            extra: self.waiting.len(),
        })
    }

    pub fn next_change_at(&self, now: Duration) -> Option<Duration> {
        if self.held {
            return None;
        }
        let cur = self.current.as_ref()?;
        let elapsed = self.last_now.map_or(Duration::ZERO, |prev| now.saturating_sub(prev));
        Some(now + cur.remaining.saturating_sub(elapsed))
    }

    fn promote_next(&mut self) {
        let Some(item) = self.waiting.pop_front() else {
            return;
        };
        let total = 1 + self.waiting.len();
        let ms = if total >= PILL_BURST_THRESHOLD { PILL_BURST_MS } else { PILL_HOLD_MS };
        self.current = Some(ActivePill { item, remaining: Duration::from_millis(ms) });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BannerEntry {
    pub aumid: String,
    pub previous: Option<u32>,
    pub written: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreDecision {
    Restore(u32),
    Delete,
    LeaveUserChanged,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BannerBackup {
    pub entries: Vec<BannerEntry>,
}

impl BannerBackup {
    pub fn contains(&self, aumid: &str) -> bool {
        self.entries.iter().any(|e| e.aumid.eq_ignore_ascii_case(aumid))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn record(&mut self, aumid: String, previous: Option<u32>, written: u32) -> bool {
        if aumid.trim().is_empty() || previous == Some(written) || self.contains(&aumid) {
            return false;
        }
        self.entries.push(BannerEntry { aumid, previous, written });
        true
    }

    pub fn remove(&mut self, aumid: &str) {
        self.entries.retain(|e| !e.aumid.eq_ignore_ascii_case(aumid));
    }

    pub fn restore_decision(entry: &BannerEntry, current: Option<u32>) -> RestoreDecision {
        if current != Some(entry.written) {
            return RestoreDecision::LeaveUserChanged;
        }
        match entry.previous {
            Some(prev) => RestoreDecision::Restore(prev),
            None => RestoreDecision::Delete,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notif(id: u32, aumid: &str, created_at_ms: i64) -> AppNotification {
        AppNotification {
            id,
            aumid: aumid.into(),
            app_name: format!("App {aumid}"),
            title: format!("Title {id}"),
            body: format!("Body {id}"),
            created_at_ms,
        }
    }

    #[test]
    fn skips_own_aumid_case_insensitively() {
        assert!(is_own_aumid("Echo.Aide"));
        assert!(is_own_aumid("echo.aide"));
        assert!(!is_own_aumid("Slack"));
    }

    #[test]
    fn nudge_marker_is_excluded_from_bell_count_and_pill_while_timers_stay() {
        let mut nudge = notif(90, OWN_AUMID, 900);
        nudge.title = NUDGE_MARKER.into();
        nudge.body.clear();
        let mut nudge_lower = notif(91, "echo.aide", 1100);
        nudge_lower.title = format!("  {NUDGE_MARKER}  ");
        let mut spoof = notif(92, "Other.App", 1200);
        spoof.title = NUDGE_MARKER.into();
        let mut timer = notif(93, OWN_AUMID, 1300);
        timer.title = "Echo Aide: Timer finished!".into();

        assert!(is_nudge_notification(&nudge));
        assert!(is_nudge_notification(&nudge_lower));
        assert!(!is_nudge_notification(&spoof));
        assert!(!is_nudge_notification(&timer));

        let mut store = NotificationStore::new();
        let first = store.sync(vec![nudge.clone(), notif(1, "Slack", 500)]);
        assert!(first.is_empty());
        assert_eq!(store.items().iter().map(|s| s.item.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(store.unread_count(), 0);

        let second = store.sync(vec![notif(1, "Slack", 500), nudge_lower, timer.clone()]);
        assert!(second.is_empty());
        assert_eq!(store.items().iter().map(|s| s.item.id).collect::<Vec<_>>(), vec![93, 1]);
        assert_eq!(store.unread_count(), 1);

        let mut queue = PillQueue::default();
        queue.push(vec![nudge, timer], Duration::from_secs(1));
        assert!(queue.view().is_none());
    }

    #[test]
    fn first_read_pops_nothing_and_own_notifications_stay_in_bell_off_pill() {
        let mut store = NotificationStore::new();
        let first = store.sync(vec![notif(1, "Mail", 1000), notif(2, OWN_AUMID, 2000), notif(3, "Slack", 3000)]);
        assert!(first.is_empty());
        assert_eq!(store.len(), 3);
        assert_eq!(store.unread_count(), 0);
        assert_eq!(store.items().iter().map(|s| s.item.id).collect::<Vec<_>>(), vec![3, 2, 1]);

        let second = store.sync(vec![
            notif(1, "Mail", 1000),
            notif(3, "Slack", 3000),
            notif(4, "Calendar", 4000),
            notif(5, "Teams", 5000),
            notif(6, "echo.aide", 6000),
        ]);
        assert_eq!(second.iter().map(|n| n.id).collect::<Vec<_>>(), vec![4, 5]);
        assert_eq!(store.unread_count(), 3);
        assert_eq!(store.items()[0].item.id, 6);

        let mut queue = PillQueue::default();
        queue.push(vec![notif(6, "echo.aide", 6000), notif(4, "Calendar", 4000)], Duration::from_secs(1));
        assert_eq!(queue.view().map(|v| (v.id, v.extra)), Some((4, 0)));

        store.mark_all_read();
        assert_eq!(store.unread_count(), 0);
    }

    #[test]
    fn bounded_store_and_remove_prevents_flicker_until_gone_from_windows() {
        let mut store = NotificationStore::with_cap(2);
        let _ = store.sync(vec![notif(1, "A", 100), notif(2, "B", 200), notif(3, "C", 300)]);
        assert_eq!(store.items().iter().map(|s| s.item.id).collect::<Vec<_>>(), vec![3, 2]);

        let arrived = store.sync(vec![notif(2, "B", 200), notif(3, "C", 300), notif(4, "D", 400)]);
        assert_eq!(arrived.len(), 1);
        assert_eq!(store.unread_count(), 1);

        assert!(store.remove(4).is_some());
        assert_eq!(store.unread_count(), 0);
        // Simulate Windows still returning id 4 before async RemoveNotification settles.
        let racy = store.sync(vec![notif(2, "B", 200), notif(3, "C", 300), notif(4, "D", 400)]);
        assert!(racy.is_empty());
        assert!(store.items().iter().all(|s| s.item.id != 4));
    }

    #[test]
    fn clear_returns_all_ids_and_empties_store() {
        let mut store = NotificationStore::new();
        let _ = store.sync(vec![notif(10, "A", 100)]);
        let _ = store.sync(vec![notif(10, "A", 100), notif(11, "B", 200)]);
        assert_eq!(store.unread_count(), 1);
        let cleared = store.clear();
        assert_eq!(cleared, vec![11, 10]);
        assert!(store.is_empty());
        assert_eq!(store.unread_count(), 0);
    }

    #[test]
    fn pill_queue_single_duration_and_hover_hold() {
        let mut q = PillQueue::default();
        let t0 = Duration::from_secs(10);
        q.push(vec![notif(1, "Slack", 1000)], t0);
        assert_eq!(q.view().map(|v| (v.id, v.extra)), Some((1, 0)));
        assert_eq!(q.next_change_at(t0), Some(t0 + Duration::from_millis(PILL_HOLD_MS)));

        q.advance_to(t0 + Duration::from_secs(2));
        q.set_held(true, t0 + Duration::from_secs(2));
        assert_eq!(q.next_change_at(t0 + Duration::from_secs(2)), None);

        // Ten seconds later while still hovered: remains visible.
        q.advance_to(t0 + Duration::from_secs(12));
        assert_eq!(q.view().map(|v| v.id), Some(1));

        // Unhover resumes for the remaining 4 seconds.
        let t_unhover = t0 + Duration::from_secs(12);
        q.set_held(false, t_unhover);
        assert_eq!(q.next_change_at(t_unhover), Some(t_unhover + Duration::from_secs(4)));
        q.advance_to(t_unhover + Duration::from_secs(4));
        assert!(q.view().is_none());
    }

    #[test]
    fn pill_queue_burst_shortens_time_and_shows_extra_count() {
        let mut q = PillQueue::default();
        let t0 = Duration::from_secs(1);
        q.push(vec![notif(1, "A", 100), notif(2, "B", 200), notif(3, "C", 300)], t0);
        let first = q.view().expect("first visible");
        assert_eq!((first.id, first.extra), (1, 2));
        assert_eq!(q.next_change_at(t0), Some(t0 + Duration::from_millis(PILL_BURST_MS)));

        let t1 = t0 + Duration::from_millis(PILL_BURST_MS);
        q.advance_to(t1);
        let second = q.view().expect("second visible");
        assert_eq!((second.id, second.extra), (2, 1));
        assert_eq!(q.next_change_at(t1), Some(t1 + Duration::from_millis(PILL_BURST_MS)));

        q.dismiss_current(t1 + Duration::from_millis(500));
        let third = q.view().expect("third visible");
        assert_eq!((third.id, third.extra), (3, 0));
    }

    #[test]
    fn banner_backup_records_and_respects_user_edits() {
        let mut backup = BannerBackup::default();
        assert!(backup.record(OWN_AUMID.into(), Some(1), 0));
        assert!(!backup.record("AlreadyZero".into(), Some(0), 0));
        assert!(backup.record("Slack".into(), Some(1), 0));
        assert!(!backup.record("slack".into(), Some(1), 0));
        assert!(backup.record("NewApp".into(), None, 0));

        assert_eq!(BannerBackup::restore_decision(&backup.entries[0], Some(0)), RestoreDecision::Restore(1));
        assert_eq!(BannerBackup::restore_decision(&backup.entries[1], Some(0)), RestoreDecision::Restore(1));
        assert_eq!(BannerBackup::restore_decision(&backup.entries[2], Some(0)), RestoreDecision::Delete);
        assert_eq!(BannerBackup::restore_decision(&backup.entries[1], Some(1)), RestoreDecision::LeaveUserChanged);
        assert_eq!(BannerBackup::restore_decision(&backup.entries[2], None), RestoreDecision::LeaveUserChanged);

        let raw = backup.to_json().unwrap();
        let parsed = BannerBackup::parse(&raw).unwrap();
        assert_eq!(parsed, backup);
    }

    #[test]
    fn pill_suppression_follows_user_state() {
        for state in 1..=4 {
            assert!(!should_pop_on_pill(state));
        }
        assert!(should_pop_on_pill(5));
        assert!(should_pop_on_pill(6));
        assert!(should_pop_on_pill(0));
    }

    #[test]
    fn age_formatting_covers_buckets() {
        crate::i18n::set_language(crate::i18n::Language::En);
        assert_eq!(format_age(10_000, 40_000), "Just now");
        assert_eq!(format_age(0, 5 * 60_000), "5 min ago");
        assert_eq!(format_age(0, 3 * 3_600_000), "3 h ago");
        assert_eq!(format_age(0, 2 * 86_400_000), "2 days ago");
    }
}
