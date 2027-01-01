//! Visibility-scoped hub requests, using the existing widget workers and feed caches.
use super::*;

impl Chat {
    pub(crate) fn open_hub_player_chooser_from_app(&mut self) {
        self.open_hub_player_chooser(String::new());
        self.dirty = true;
    }

    pub(super) fn open_hub_player_chooser(&mut self, note: String) {
        self.hub_player_worker.open(&mut self.view.hub.player_picker, note, self.view.hub.player_icon);
    }

    pub(super) fn close_hub_player_chooser(&mut self) {
        self.hub_player_worker.close(&mut self.view.hub.player_picker, self.view.hub.player_icon);
    }

    pub(crate) fn launch_hub_player(&mut self) {
        let echo_core::hub::PlayerChoice::App(player) = self.view.hub.player.clone() else {
            return;
        };
        self.hub_player_worker.launch(player);
    }

    pub(super) fn sync_hub_player(&mut self) {
        let active = self.hub_visible();
        let res = self.hub_player_worker.poll(
            &mut self.view.hub.player_picker,
            &self.view.hub.player,
            &mut self.view.hub.player_icon,
            Some(&self.dir),
            self.scale,
            active,
        );
        self.dirty |= res.changed;
        if let Some(player) = res.missing {
            let _ = self.save_hub_player(echo_core::hub::PlayerChoice::Unset);
            self.open_hub_player_chooser(echo_core::i18n::tr_args(
                "{name} is no longer on this PC",
                &[("name", player.name.as_str())],
            ));
        } else if let Some(player) = res.failed {
            self.open_hub_player_chooser(echo_core::i18n::tr_args(
                "{name} did not start",
                &[("name", player.name.as_str())],
            ));
        }
    }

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
            let key = (data.calendar.seq, data.calendar.last_fetched, date, echo_core::i18n::language());
            if self.view.hub.agenda_key != Some(key) {
                if let Some(calendar) = data.calendar.calendar.clone() {
                    let events = calendar.between(date, date.plus_days(1), &echo_platform::timefmt::local_offset_secs);
                    self.view.hub.agenda_key = Some(key);
                    self.view.hub.agenda = Some(Content {
                        rows: echo_core::hub::agenda_rows(&events),
                        note: tr("No events today").into(),
                        ..Content::default()
                    });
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
            let mut quotas = data.readings.quota.clone();
            let lang = if echo_core::i18n::language() == echo_core::i18n::Language::Uk { "uk" } else { "en" };
            let cache = crate::shell::quota_sources::shared(lang);
            for (i, id) in ["claude", "chatgpt"].into_iter().enumerate() {
                if let Some(q) = cache.peek(id) {
                    quotas[i] = crate::shell::quota_sources::view(q);
                }
            }
            let rows = echo_core::hub::limits_rows(&quotas);
            let note =
                if rows.is_empty() { echo_core::quota_view::reason(0, &quotas[0]).into() } else { String::new() };
            values.insert("limits", Content { rows, note, ..Content::default() });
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
        if self.hub_has("downloads") && self.view.hub.downloads != data.tools.downloads {
            self.view.hub.downloads = data.tools.downloads.clone();
            self.dirty = true;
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
        if self.hub_has("map") {
            let city = self.view.map.core.location_name.trim();
            values.insert(
                "map",
                Content {
                    note: if city.is_empty() { tr("Open map").into() } else { format!("{} · {city}", tr("Map")) },
                    ..Content::default()
                },
            );
        }
        if self.view.hub.external != values {
            self.view.hub.external = values;
            self.dirty = true;
        }
    }
    pub(super) fn prime_hub(&mut self) {
        self.sync_hub_player();
        if !self.hub_visible() {
            return;
        }
        let s = &self.conversation.settings;
        for id in ["weather", "news", "projects"] {
            if (id == "weather" || self.hub_has(id)) && !self.widgets.live.contains_key(&format!("hub:{id}")) {
                if let Some(w) = widgets::hub_cached(&self.dir, s, id) {
                    self.widgets.live.insert(format!("hub:{id}"), w);
                }
            }
        }
        if self.hub_has("rates") && !self.widgets.live.contains_key("hub:rates") {
            if let Ok(rates) = widgets::hub_rates(&self.dir, s, true) {
                self.widgets.live.insert(
                    "hub:rates".into(),
                    Widget::Currency {
                        crypto: false,
                        query: (1.0, rates.from.clone(), rates.to.clone()),
                        state: echo_core::widgets::Load::Ready(rates),
                    },
                );
            }
        }
        if self.hub_has("system") {
            self.sample_hub_system();
        }
        self.hub_map_city();
    }

    fn sample_hub_system(&mut self) {
        let h = echo_platform::hardware::immediate();
        self.widgets.live.insert(
            "hub:system".into(),
            Widget::Hardware {
                state: echo_core::widgets::Load::Ready(echo_core::widgets::Hardware {
                    cpu: h.cpu,
                    ram_used_gb: h.ram_used_gb,
                    ram_total_gb: h.ram_total_gb,
                    disks: h.disks,
                }),
            },
        );
        self.view.hub.system_due = Some(Instant::now() + Duration::from_secs(1));
    }

    fn hub_map_city(&mut self) {
        if !self.view.map.core.query.is_empty() {
            return;
        }
        let weather = self.widgets.live.get("hub:weather").and_then(|w| {
            if let Widget::Weather { state: echo_core::widgets::Load::Ready(w), .. } = w {
                Some(w)
            } else {
                None
            }
        });
        let city =
            echo_core::hub::map_city(&self.conversation.settings.default_city, weather.map_or("", |w| w.city.as_str()))
                .to_owned();
        let coords = weather
            .and_then(|w| w.sky.latitude.zip(w.sky.longitude))
            .or_else(|| echo_brain::feeds::weather::builtin_city(&city).map(|c| (c.latitude, c.longitude)));
        if let Some((lat, lon)) = coords {
            self.view.map.core.apply_location(echo_core::widgets::map::MapLocation {
                lat,
                lon,
                display_name: city.clone(),
            });
        }
        self.view.map.search = echo_core::textbox::TextBox::from_text(&city);
        self.view.map.core.location_name = city;
    }

    pub(crate) fn hub_visible(&self) -> bool {
        self.visible
            && !self.minimized()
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
        let reply = self.view.hub.rates_rx.as_ref().map(|rx| rx.try_recv());
        if matches!(reply, Some(Err(std::sync::mpsc::TryRecvError::Disconnected))) {
            self.view.hub.rates_rx = None;
        }
        if let Some(Ok((choice, rates))) = reply {
            self.view.hub.rates_rx = None;
            if choice == self.conversation.settings {
                self.widgets.live.insert(
                    "hub:rates".into(),
                    Widget::Currency {
                        crypto: false,
                        query: (1.0, rates.from.clone(), rates.to.clone()),
                        state: echo_core::widgets::Load::Ready(rates),
                    },
                );
                self.dirty = true;
            }
        }

        if let Some(name) = self.view.hub.account_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.view.hub.account = name;
            self.view.hub.account_loaded = true;
            self.view.hub.account_rx = None;
            self.dirty = true;
        }
        self.sync_hub_player();
        if !self.hub_visible() {
            self.view.hub.due = None;
            self.view.hub.system_due = None;
            return;
        }
        if self.hub_has("system") && self.view.hub.system_due.is_none_or(|at| at <= Instant::now()) {
            self.sample_hub_system();
            self.dirty = true;
        }
        self.hub_map_city();
        if self.view.hub.due.is_some_and(|at| at > Instant::now()) {
            return;
        }
        self.view.hub.due = Some(Instant::now() + Duration::from_secs(60));
        self.dirty = true;
        self.prime_hub();
        if self.hub_has("rates") && self.view.hub.rates_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let (dir, s) = (self.dir.clone(), self.conversation.settings.clone());
            if std::thread::Builder::new()
                .name("echo-hub-rates".into())
                .spawn(move || {
                    if let Ok(rates) = widgets::hub_rates(&dir, &s, false) {
                        let _ = tx.send((s, rates));
                    }
                    uiloop::post(Event::WorkerReady);
                })
                .is_ok()
            {
                self.view.hub.rates_rx = Some(rx);
            }
        }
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
                "rates" => continue,
                "system" => continue,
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
