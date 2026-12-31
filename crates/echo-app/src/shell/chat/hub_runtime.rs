//! Visibility-scoped hub requests, using the existing widget workers and feed caches.
use super::*;

impl Chat {
    pub(crate) fn hub_has(&self, id: &str) -> bool {
        self.hub_visible() && self.view.hub.cards.iter().any(|c| c.id == id)
    }
    pub(crate) fn hub_snapshot(&mut self, data: &crate::shell::view::BarData) {
        if !self.hub_visible() {
            return;
        }
        let spring = data.actions.motion.resolve(echo_gfx::motion_prefs().reduced).app_slot;
        if self.view.hub.spring != spring {
            self.view.hub.spring = spring;
            self.dirty = true;
        }
        if self.view.hub.music != data.actions.music {
            self.view.hub.music = data.actions.music.clone();
            self.dirty = true;
        }
        use super::super::hub::Content;
        let mut values = HashMap::new();
        if self.hub_has("today") && data.calendar.connected {
            let (year, month, day, _) = data.system.date;
            let date = echo_core::ics::Date::new(year, month, day);
            let key = (data.calendar.seq, data.calendar.last_fetched, date);
            if self.view.hub.agenda_key != Some(key) {
                if let Some(calendar) = data.calendar.calendar.clone() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    if std::thread::Builder::new()
                        .name("echo-hub-agenda".into())
                        .spawn(move || {
                            let events =
                                calendar.between(date, date.plus_days(1), &echo_platform::timefmt::local_offset_secs);
                            let _ = tx.send((key, events));
                            uiloop::post(Event::WorkerReady);
                        })
                        .is_ok()
                    {
                        self.view.hub.agenda_key = Some(key);
                        self.view.hub.agenda_rx = Some(rx);
                        self.view.hub.agenda = None;
                    }
                }
            }
            if let Some((received, events)) = self.view.hub.agenda_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.view.hub.agenda_rx = None;
                if received == key {
                    self.view.hub.agenda = Some(Content {
                        rows: echo_core::hub::agenda_rows(&events),
                        note: tr("No events today").into(),
                        ..Content::default()
                    });
                }
            }
            values.insert("today", super::super::hub::calendar_content(true, self.view.hub.agenda.clone()));
        } else {
            self.view.hub.agenda = None;
            self.view.hub.agenda_key = None;
            self.view.hub.agenda_rx = None;
        }
        if self.hub_has("timer") {
            if let Some((name, time)) = data.actions.timer.timers.first() {
                values.insert("timer", Content { big: time.clone(), note: name.clone(), rows: Vec::new() });
            } else if data.actions.timer.pomodoro.is_some() {
                values.insert(
                    "timer",
                    Content {
                        big: data.actions.timer.pomodoro_time.clone(),
                        note: tr("Pomodoro").into(),
                        rows: Vec::new(),
                    },
                );
            }
        }
        if self.hub_has("music") {
            if let Some(music) = &data.actions.music {
                values.insert(
                    "music",
                    Content { rows: vec![(music.title.clone(), music.artist.clone())], ..Content::default() },
                );
            }
        }
        if self.hub_has("limits") {
            let rows = data
                .readings
                .quota
                .iter()
                .enumerate()
                .filter(|(_, q)| q.available)
                .flat_map(|(i, q)| {
                    q.windows.iter().map(move |w| {
                        (format!("{} · {}", echo_core::quota_view::NAMES[i], w.label), format!("{:.0}%", w.used()))
                    })
                })
                .collect();
            values.insert("limits", Content { rows, ..Content::default() });
        }
        if self.hub_has("clipboard") {
            values.insert(
                "clipboard",
                Content {
                    rows: data.hub_notes.iter().map(|line| (line.clone(), String::new())).collect(),
                    ..Content::default()
                },
            );
        }
        if self.hub_has("recorder") {
            if let Some(time) = data.actions.recorder.text() {
                values.insert("recorder", Content { big: time, note: data.actions.recorder.name(), rows: Vec::new() });
            } else if let Some(recording) = data.actions.recorder_view.recent.first() {
                values.insert(
                    "recorder",
                    Content { big: recording.duration.clone(), note: recording.title.clone(), rows: Vec::new() },
                );
            }
        }
        if self.hub_has("speedtest") {
            if let Some(entry) = data.speed.entries.first() {
                values.insert(
                    "speedtest",
                    Content {
                        big: echo_core::speedtest::speed_text(entry.down),
                        note: format!(
                            "{} · {} {}",
                            tr("Mbit/s"),
                            echo_core::speedtest::speed_text(entry.up),
                            tr("Upload")
                        ),
                        rows: Vec::new(),
                    },
                );
            }
        }
        if self.view.hub.external != values {
            self.view.hub.external = values;
            self.dirty = true;
        }
    }
    pub(crate) fn hub_visible(&self) -> bool {
        self.visible
            && self.conversation.messages().next().is_none()
            && self.view.side.is_none()
            && self.view.settings.is_none()
            && self.view.recordings_page.is_none()
    }
    pub(crate) fn take_hub_media(&mut self) -> Option<echo_core::bar_actions::MediaCommand> {
        self.view.hub.media.take()
    }
    pub(crate) fn take_hub_open(&mut self) -> Option<&'static str> {
        self.view.hub.open.take()
    }

    pub(super) fn sync_hub(&mut self) {
        if let Some(name) = self.view.hub.account_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.view.hub.account = name;
            self.view.hub.account_loaded = true;
            self.view.hub.account_rx = None;
            self.dirty = true;
        }
        if !self.hub_visible() {
            self.view.hub.due = None;
            return;
        }
        if self.view.hub.due.is_some_and(|at| at > Instant::now()) {
            return;
        }
        self.view.hub.due = Some(Instant::now() + Duration::from_secs(60));
        self.dirty = true;
        if !self.view.hub.account_loaded && self.view.hub.account_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new()
                .name("echo-hub-account".into())
                .spawn(move || {
                    let _ = tx.send(echo_platform::account::display_name());
                    uiloop::post(Event::WorkerReady);
                })
                .is_ok()
            {
                self.view.hub.account_rx = Some(rx);
            }
        }
        let mut ids: Vec<_> =
            self.view.hub.cards.iter().map(|c| c.id.clone()).filter(|id| id != "forecast" && id != "weather").collect();
        ids.push("weather".into());
        for id in ids {
            let tab = match id.as_str() {
                "weather" if !self.conversation.settings.default_city.trim().is_empty() => SideTab::Weather,
                "rates" => SideTab::Currency,
                "system" => SideTab::Hardware,
                "projects" => SideTab::Projects,
                "news" => SideTab::News,
                _ => continue,
            };
            let key = format!("hub:{id}");
            // One outstanding request per card; a failed source is retried on the next visible minute.
            let loading = self.widgets.live.get(&key).is_some_and(|w| {
                matches!(
                    w,
                    Widget::Weather { state: echo_core::widgets::Load::Loading, .. }
                        | Widget::Currency { state: echo_core::widgets::Load::Loading, .. }
                        | Widget::Hardware { state: echo_core::widgets::Load::Loading }
                        | Widget::Projects { state: echo_core::widgets::Load::Loading }
                        | Widget::News { state: echo_core::widgets::Load::Loading, .. }
                )
            });
            if loading {
                continue;
            }
            let (widget, work) = tab.open(widgets::now_ms());
            self.widgets.live.entry(key.clone()).or_insert(widget);
            if let Some(work) = work {
                self.widgets.runner.perform(&key, work);
            }
        }
    }
}
