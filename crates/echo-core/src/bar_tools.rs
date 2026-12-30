//! Decisions shared by the bar tools and their headless tests.
use crate::{
    i18n::{language, tr, trn, Language},
    quick::{Command, QuickState, Radio},
    textbox::TextBox,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecycleState {
    pub items: u64,
    pub bytes: u64,
    pub available: bool,
}

impl RecycleState {
    pub fn summary(self) -> String {
        if !self.available {
            return tr("Recycle Bin unavailable").into();
        }
        if self.items == 0 {
            return tr("Empty").into();
        }
        let (value, unit) = if self.bytes < 1024 {
            (self.bytes.to_string(), "B")
        } else if self.bytes < 1024 * 1024 {
            ((self.bytes / 1024).to_string(), "KB")
        } else {
            let gb = self.bytes >= 1024 * 1024 * 1024;
            (
                format!("{:.1}", self.bytes as f64 / if gb { 1073741824.0 } else { 1048576.0 }),
                if gb { "GB" } else { "MB" },
            )
        };
        let value = if language() == Language::Uk { value.replace('.', ",") } else { value };
        format!("{} · {} {}", trn(self.items, "{n} file", "{n} files"), value, tr(unit))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioChip {
    Wifi,
    Bluetooth,
    Hotspot,
    Airplane,
}

impl RadioChip {
    pub fn state(self, s: &QuickState) -> Option<bool> {
        match self {
            Self::Wifi => s.wifi.radio,
            Self::Bluetooth => s.bluetooth,
            Self::Hotspot => s.hotspot,
            Self::Airplane => s.airplane(),
        }
    }
    pub fn toggle(self, s: &QuickState) -> Option<Command> {
        let on = !self.state(s)?;
        Some(match self {
            Self::Wifi => Command::SetRadio(Radio::Wifi, on),
            Self::Bluetooth => Command::SetRadio(Radio::Bluetooth, on),
            Self::Hotspot => Command::Hotspot(on),
            Self::Airplane => Command::Airplane(on),
        })
    }
}

#[derive(Default)]
pub struct Calculator {
    pub input: TextBox,
}
impl Calculator {
    pub fn result(&self) -> Option<String> {
        crate::resolve::evaluate_calc(self.input.text())
            .map(|r| r.1)
            .or_else(|| self.input.text().trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n.to_string()))
    }
    pub fn press(&mut self, key: &str) {
        match key {
            "C" => self.input = TextBox::new(),
            "sqrt" => {
                let value = format!("sqrt({})", self.input.text());
                self.input = TextBox::new();
                self.input.insert(&value);
            }
            _ => {
                self.input.end(false);
                self.input.insert(key);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct IpCalculator {
    pub input: TextBox,
    pub cidr: u8,
    pub split_prefix: u8,
    pub page: usize,
    pub jump_page: TextBox,
    pub copied_key: Option<String>,
}
impl Default for IpCalculator {
    fn default() -> Self {
        Self {
            input: TextBox::from_text("192.168.1.1"),
            cidr: 24,
            split_prefix: 26,
            page: 1,
            jump_page: TextBox::from_text("1"),
            copied_key: None,
        }
    }
}
impl IpCalculator {
    pub const PAGE_SIZE: usize = 50;

    /// Call after `self.input` is edited to sync `/cidr`, reset pagination and update split prefix.
    pub fn on_input_changed(&mut self) {
        self.page = 1;
        self.jump_page = TextBox::from_text("1");
        if let Some((_, rest)) = self.input.text().split_once('/') {
            if let Ok(c) = rest.trim().parse::<u8>() {
                if (1..=32).contains(&c) {
                    self.cidr = c;
                    self.split_prefix = (c + 2).min(32);
                }
            }
        }
    }
    pub fn set_input(&mut self, value: &str) {
        self.input = TextBox::from_text(value);
        self.on_input_changed();
    }
    pub fn apply_preset(&mut self, ip: &str, cidr: u8) {
        let cidr = cidr.clamp(1, 32);
        self.input = TextBox::from_text(ip);
        self.cidr = cidr;
        self.split_prefix = (cidr + 2).min(32);
        self.page = 1;
        self.jump_page = TextBox::from_text("1");
    }
    pub fn preset(&mut self, value: &str) {
        if let Some((ip, rest)) = value.trim().split_once('/') {
            if let Ok(c) = rest.trim().parse::<u8>() {
                if (1..=32).contains(&c) {
                    self.apply_preset(ip.trim(), c);
                    return;
                }
            }
        }
        self.set_input(value);
    }
    pub fn subnet(&self) -> Option<crate::widgets::ipcalc::SubnetInfo> {
        crate::widgets::ipcalc::calculate_subnet(self.input.text(), Some(self.cidr))
    }
    pub fn set_cidr(&mut self, cidr: u8) {
        let c = cidr.clamp(1, 32);
        // Strip a valid `/n` suffix so changing the prefix keeps the address and uses `c`.
        if let Some((ip, rest)) = self.input.text().split_once('/') {
            if rest.trim().parse::<u8>().is_ok_and(|n| (1..=32).contains(&n)) {
                self.input = TextBox::from_text(ip.trim());
            }
        }
        self.cidr = c;
        self.page = 1;
        self.jump_page = TextBox::from_text("1");
        if self.split_prefix <= c {
            self.split_prefix = (c + 2).min(32);
        }
    }
    pub fn prefix(&mut self, delta: i8) {
        let cidr = (i16::from(self.cidr) + i16::from(delta)).clamp(1, 32) as u8;
        self.set_cidr(cidr);
    }
    pub fn set_split_prefix(&mut self, target: u8) {
        let min = (self.cidr + 1).min(32);
        self.split_prefix = target.clamp(min, 32);
        self.page = 1;
        self.jump_page = TextBox::from_text("1");
    }
    pub fn split_prefix(&mut self, delta: i8) {
        let min = (self.cidr + 1).min(32);
        let next = (i16::from(self.split_prefix) + i16::from(delta)).clamp(i16::from(min), 32) as u8;
        self.set_split_prefix(next);
    }
    pub fn split(&self) -> Option<crate::widgets::ipcalc::SubnetSplitResult> {
        let s = self.subnet()?;
        if s.cidr >= 32 {
            return None;
        }
        let target = self.split_prefix.max((s.cidr + 1).min(32));
        Some(crate::widgets::ipcalc::split_subnet_paginated(
            &s.network_address,
            s.cidr,
            target,
            self.page,
            Self::PAGE_SIZE,
        ))
    }
    pub fn set_page(&mut self, page: usize) {
        let pages = self.split().map_or(1, |s| s.total_pages.max(1));
        self.page = page.clamp(1, pages);
        self.jump_page = TextBox::from_text(&self.page.to_string());
    }
    pub fn turn(&mut self, delta: i8) {
        let next = self.page.saturating_add_signed(delta as isize);
        self.set_page(next);
    }
    pub fn commit_jump(&mut self) {
        if let Ok(parsed) = self.jump_page.text().trim().parse::<usize>() {
            self.set_page(parsed);
        } else {
            self.jump_page = TextBox::from_text(&self.page.to_string());
        }
    }
    pub fn mark_copied(&mut self, key: Option<&str>) {
        self.copied_key = key.map(str::to_string);
    }
    pub fn is_copied(&self, key: &str) -> bool {
        self.copied_key.as_deref() == Some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calculator_keypad_and_examples() {
        let mut c = Calculator::default();
        for key in ["1", "6"] {
            c.press(key);
        }
        c.press("sqrt");
        assert_eq!(c.result().as_deref(), Some("4"));
        c.press("C");
        assert_eq!(c.result(), None);
        c.press("15% of 2400");
        assert_eq!(c.result().as_deref(), Some("360"));
        c.press("/0");
        assert_eq!(c.result(), None);
    }
    #[test]
    fn radio_commands_require_available_state() {
        let mut s = QuickState::default();
        assert_eq!(RadioChip::Wifi.toggle(&s), None);
        s.wifi.radio = Some(true);
        assert_eq!(RadioChip::Wifi.toggle(&s), Some(Command::SetRadio(Radio::Wifi, false)));
        s.bluetooth = Some(false);
        assert_eq!(RadioChip::Bluetooth.toggle(&s), Some(Command::SetRadio(Radio::Bluetooth, true)));
        assert_eq!(RadioChip::Airplane.toggle(&s), Some(Command::Airplane(true)));
    }
    #[test]
    fn recycle_empty_full_and_byte_boundaries() {
        let s = RecycleState { available: true, ..Default::default() };
        assert_eq!(s.summary(), tr("Empty"));
        let full = RecycleState { items: 2, bytes: 1536, ..s }.summary();
        assert!(full.ends_with(&format!("1 {}", tr("KB"))));
    }
    #[test]
    fn ip_presets_prefix_boundaries_and_pages() {
        let mut ip = IpCalculator::default();
        assert_eq!(ip.input.text(), "192.168.1.1");
        assert_eq!(ip.cidr, 24);
        assert_eq!(ip.split_prefix, 26);
        assert_eq!(ip.subnet().unwrap().network_address, "192.168.1.0");
        ip.turn(100);
        assert_eq!(ip.page, 1);

        // Typing "10.0.0.1/8" changes the prefix and split prefix, and resets page.
        ip.set_input("10.0.0.1/8");
        assert_eq!(ip.cidr, 8);
        assert_eq!(ip.split_prefix, 10);
        assert_eq!(ip.page, 1);
        assert_eq!(ip.subnet().unwrap().network_address, "10.0.0.0");

        // Changing the prefix keeps the address; split prefix follows only when <= new cidr.
        ip.set_cidr(16);
        assert_eq!(ip.input.text(), "10.0.0.1");
        assert_eq!(ip.cidr, 16);
        assert_eq!(ip.split_prefix, 18);
        assert_eq!(ip.subnet().unwrap().ip, "10.0.0.1");
        assert_eq!(ip.subnet().unwrap().cidr, 16);

        // When split_prefix is already larger than the new cidr, it stays put.
        ip.set_split_prefix(26);
        ip.set_cidr(20);
        assert_eq!(ip.split_prefix, 26);
        // Moving cidr past split_prefix pushes split_prefix to (cidr + 2).min(32).
        ip.set_cidr(28);
        assert_eq!(ip.split_prefix, 30);

        // Page jump is clamped to 1..=total_pages (10.0.0.1/16 split to /26 => 1024 subnets => 21 pages).
        ip.apply_preset("10.0.0.1", 16);
        ip.set_split_prefix(26);
        let total = ip.split().unwrap().total_pages;
        assert_eq!(total, 21);
        ip.jump_page = TextBox::from_text("9999");
        ip.commit_jump();
        assert_eq!(ip.page, 21);
        assert_eq!(ip.jump_page.text(), "21");
        ip.jump_page = TextBox::from_text("0");
        ip.commit_jump();
        assert_eq!(ip.page, 1);
        assert_eq!(ip.jump_page.text(), "1");
        ip.turn(1);
        assert_eq!(ip.page, 2);
        ip.jump_page = TextBox::from_text("bad");
        ip.commit_jump();
        assert_eq!(ip.page, 2);
        assert_eq!(ip.jump_page.text(), "2");

        // Copied key tracks only the copied field and clears.
        assert!(!ip.is_copied("net"));
        ip.mark_copied(Some("net"));
        assert!(ip.is_copied("net"));
        assert!(!ip.is_copied("bcast"));
        ip.mark_copied(Some("bcast"));
        assert!(!ip.is_copied("net"));
        assert!(ip.is_copied("bcast"));
        ip.mark_copied(None);
        assert!(!ip.is_copied("bcast"));

        ip.prefix(100);
        assert_eq!(ip.cidr, 32);
        assert_eq!(ip.subnet().unwrap().cidr, 32);
        assert!(ip.split().is_none());
        ip.split_prefix(-100);
        assert_eq!(ip.split_prefix, 32);
        ip.preset("bad");
        assert!(ip.subnet().is_none());
    }
}

/// Only the state shown on placed bar faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarQuickNeeds {
    pub wifi: bool,
    pub bluetooth: bool,
    pub hotspot: bool,
    pub dark: bool,
}
impl BarQuickNeeds {
    pub fn placed(layout: &crate::settings::BarLayout) -> Self {
        let has = |id| layout.entries.iter().any(|e| e.id == id);
        let radios = has("airplane") || has("quick_toggles");
        Self {
            wifi: radios || has("wifi"),
            bluetooth: radios || has("bluetooth"),
            hotspot: has("hotspot") || has("quick_toggles"),
            dark: has("windows_theme"),
        }
    }
    pub fn any(self) -> bool {
        self.wifi || self.bluetooth || self.hotspot || self.dark
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BarQuickState {
    pub needs: BarQuickNeeds,
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub hotspot: Option<bool>,
    pub dark: Option<bool>,
}
impl BarQuickState {
    pub fn merge(self, state: &mut QuickState, busy: bool, stale: bool) -> bool {
        if busy || stale {
            return false;
        }
        if self.needs.wifi {
            state.wifi.radio = self.wifi;
        }
        if self.needs.bluetooth {
            state.bluetooth = self.bluetooth;
        }
        if self.needs.hotspot {
            state.hotspot = self.hotspot;
        }
        if self.needs.dark {
            state.dark = self.dark;
        }
        self.needs.any()
    }
}

/// The old bar requested an empty category, which the news service resolves to IT.
pub fn bar_news_topic(layout: &crate::settings::BarLayout) -> &str {
    layout
        .items
        .get("news")
        .and_then(|item| item.get("category"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("it")
}

/// Tooltip for the bar news chip: "title — source", or "title" without source, or unavailable.
pub fn news_chip_tooltip(article: Option<&crate::widgets::NewsArticle>) -> String {
    match article {
        Some(a) if !a.title.is_empty() && !a.source.is_empty() => format!("{} — {}", a.title, a.source),
        Some(a) if !a.title.is_empty() => a.title.clone(),
        _ => tr("News unavailable").into(),
    }
}

#[cfg(test)]
mod bar_refresh_tests {
    use super::*;
    use crate::settings::{BarEntry, BarLayout};
    #[test]
    fn placed_faces_select_minimum_reads() {
        for (id, expected) in [
            ("clock", (false, false, false, false)),
            ("wifi", (true, false, false, false)),
            ("bluetooth", (false, true, false, false)),
            ("hotspot", (false, false, true, false)),
            ("windows_theme", (false, false, false, true)),
            ("airplane", (true, true, false, false)),
            ("quick_toggles", (true, true, true, false)),
        ] {
            let layout =
                BarLayout { entries: vec![BarEntry { id: id.into(), ..Default::default() }], ..Default::default() };
            let n = BarQuickNeeds::placed(&layout);
            assert_eq!((n.wifi, n.bluetooth, n.hotspot, n.dark), expected, "{id}");
        }
    }
    #[test]
    fn merge_preserves_panel_data_and_rejects_busy_or_stale_reads() {
        let mut state = QuickState::default();
        state.wifi.radio = Some(false);
        state.wifi.denied = true;
        state.dark = Some(true);
        state.hotspot = Some(true);
        let before = state.clone();
        let answer = BarQuickState {
            needs: BarQuickNeeds { wifi: true, dark: true, ..Default::default() },
            wifi: Some(true),
            dark: None,
            ..Default::default()
        };
        for (busy, stale) in [(true, false), (false, true), (true, true)] {
            assert!(!answer.merge(&mut state, busy, stale));
            assert_eq!(state, before);
        }
        assert!(answer.merge(&mut state, false, false));
        let mut expected = before;
        expected.wifi.radio = Some(true);
        expected.dark = None;
        assert_eq!(state, expected);
    }
    #[test]
    fn news_matches_old_bar_default_and_accepts_configured_category() {
        let mut layout = BarLayout::default();
        assert_eq!(bar_news_topic(&layout), "it");
        layout.items.entry("news".into()).or_default().insert("category".into(), serde_json::json!("science"));
        assert_eq!(bar_news_topic(&layout), "science");
        layout.items.get_mut("news").unwrap().insert("category".into(), serde_json::json!(" "));
        assert_eq!(bar_news_topic(&layout), "it");
    }
    #[test]
    fn news_chip_tooltip_formats_title_source_and_empty_state() {
        use crate::widgets::NewsArticle;
        assert_eq!(news_chip_tooltip(None), tr("News unavailable"));
        let blank = NewsArticle::default();
        assert_eq!(news_chip_tooltip(Some(&blank)), tr("News unavailable"));
        let no_src = NewsArticle { title: "Headline".into(), ..Default::default() };
        assert_eq!(news_chip_tooltip(Some(&no_src)), "Headline");
        let full = NewsArticle { title: "Headline".into(), source: "Wire".into(), ..Default::default() };
        assert_eq!(news_chip_tooltip(Some(&full)), "Headline — Wire");
    }
}
