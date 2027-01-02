//! What the side panels and the model menu ask of the window. A child of `window`.

use super::*;
use echo_brain::providers::ModelInfo;
use echo_core::{
    chat::panels,
    settings_store,
    widgets::{Effect as Work, Load},
};
use std::sync::mpsc::TryRecvError;

/// Rates are asked for this many units, so that even tiny cross rates keep their digits.
const RATE_AMOUNT: f64 = 1_000_000.0;

impl Chat {
    /// Puts `widget` behind `tab` and starts its work.
    fn put(&mut self, tab: SideTab, widget: Widget, work: Option<Work>) {
        self.widgets.live.insert(tab.id().to_owned(), widget);
        if let Some(work) = work {
            self.widgets.runner.perform(tab.id(), work);
        }
    }

    fn rates(&mut self, crypto: bool, from: String, to: String) {
        let widget = Widget::Currency { crypto, query: (RATE_AMOUNT, from.clone(), to.clone()), state: Load::Loading };
        self.put(SideTab::Currency, widget, Some(Work::Rates { crypto, amount: RATE_AMOUNT, from, to }));
    }

    fn weather(&mut self, city: Option<String>) {
        let widget = Widget::Weather { city: city.clone(), state: Load::Loading };
        self.put(SideTab::Weather, widget, Some(Work::Weather(city)));
    }

    pub(super) fn open_tab(&mut self, tab: PanelTab) {
        self.close_settings();
        self.view.side = Some(tab);
        self.view.focus_field = true;
        self.view.panel.scroll = Default::default();
        self.view.panel.content_h = 0.0;
        self.view.panel.today = today();
        self.refresh_clipboard();
        let Some(side) = tab.widget() else { return };
        let both: &[SideTab] = match side {
            SideTab::Timer => &[SideTab::Timer, SideTab::Stopwatch],
            _ => std::slice::from_ref(&side),
        };
        for &item in both {
            if self.widgets.live.contains_key(item.id()) {
                continue;
            }
            match item {
                SideTab::Currency => self.rates(self.view.panel.crypto, String::new(), String::new()),
                _ => {
                    let (widget, work) = item.open(widgets::now_ms());
                    self.put(item, widget, work);
                }
            }
        }
    }

    /// A tile of the empty chat opens its view in place of the feed.
    pub(super) fn open_widget(&mut self, id: &str) {
        let Some(tab) = PanelTab::from_id(id) else { return };
        self.close_popups();
        self.view.panel.companion = true;
        self.open_tab(tab);
    }

    /// The converter's source and target as shown now.
    fn pair(&self) -> (String, String) {
        let panel = &self.view.panel;
        let mode = usize::from(panel.crypto);
        panel.rates[mode].as_ref().map_or_else(|| panel.currency_pair[mode].clone(), |r| (r.from.clone(), r.to.clone()))
    }

    pub(super) fn panel_action(&mut self, action: PanelMsg) {
        match action {
            PanelMsg::Screen(msg) => self.screen_action(msg),
            PanelMsg::Tab(tab) => self.open_tab(tab),
            PanelMsg::Close => self.view.side = None,
            PanelMsg::CalcKey(key) => {
                let next = tabs::press_key(self.view.calc.text(), key);
                self.set_expression(&next);
            }
            PanelMsg::CalcExample(example) => self.set_expression(example),
            PanelMsg::CurrencyMode(crypto) => {
                self.view.panel.crypto = crypto;
                let (from, to) = self.pair();
                self.rates(crypto, from, to);
            }
            PanelMsg::CurrencyRefresh => {
                let (from, to) = self.pair();
                self.rates(self.view.panel.crypto, from, to);
            }
            PanelMsg::Swap => {
                let (from, to) = self.pair();
                self.rates(self.view.panel.crypto, to, from);
            }
            PanelMsg::Pair(from, to) => self.rates(self.view.panel.crypto, from, to),
            PanelMsg::Topic(topic) => {
                self.view.panel.scroll = Default::default();
                let widget = Widget::News { topic: topic.into(), state: Load::Loading };
                self.put(SideTab::News, widget, Some(Work::News { topic: topic.into(), force: false }));
            }
            PanelMsg::NewsRefresh => self.press_widget(SideTab::News.id().into(), &Cmd::Refresh),
            PanelMsg::City(city) => self.weather(Some(city)),
            PanelMsg::FindCity => {
                let city = self.view.panel.city.text().trim().to_owned();
                if !city.is_empty() {
                    let default = self.view.panel.default_city.clone();
                    panels::remember_city(&mut self.view.panel.recent, &city, &default);
                    self.view.panel.city = Default::default();
                    self.weather(Some(city));
                }
            }
            PanelMsg::DefaultCity => {
                let shown = self.widgets.live.get(SideTab::Weather.id());
                let Some(Widget::Weather { city: Some(city), .. }) = shown else { return };
                let city = city.clone();
                if let Err(e) = self.save_settings(|s| s.default_city.clone_from(&city)) {
                    self.view.notice = e.to_string();
                }
            }
            PanelMsg::WeatherRefresh => self.press_widget(SideTab::Weather.id().into(), &Cmd::Refresh),
        }
        self.dirty = true;
    }

    fn set_expression(&mut self, expression: &str) {
        self.view.calc = echo_core::textbox::TextBox::from_text(expression);
        self.calculate(expression);
    }

    pub(super) fn save_hub_cards(&mut self, cards: Vec<echo_core::hub::Card>) -> std::io::Result<()> {
        self.save_settings(|s| s.hub_cards_8a = cards)
    }

    pub(super) fn save_map_location(&mut self, location: echo_core::widgets::map::MapLocation) -> std::io::Result<()> {
        self.save_settings(|s| s.map_location = Some(location))
    }

    pub(super) fn save_hub_rates(&mut self, choice: echo_core::hub::RatesChoice) -> std::io::Result<()> {
        self.widgets.live.remove("hub:rates");
        self.view.hub.due = None;
        self.view.hub.rates_rx = None;
        self.save_settings(|s| s.hub_rates = choice)
    }

    pub(super) fn save_hub_player(&mut self, choice: echo_core::hub::PlayerChoice) -> std::io::Result<()> {
        self.save_settings(|s| s.hub_player = choice)
    }

    fn save_settings(&mut self, change: impl FnOnce(&mut Settings)) -> std::io::Result<()> {
        let settings = settings_store::update(&self.dir, change)?;
        self.set_settings(&settings);
        self.effects.push(Effect::Changed);
        Ok(())
    }

    /// Opens the model menu and asks the provider for its models on a worker.
    pub(super) fn open_models(&mut self, refresh: bool) {
        self.view.models.providers = false;
        self.view.models_open = true;
        let (factory, provider, settings) = self.conversation.lister();
        let known = self.view.models.of == provider && self.view.models.list.as_ref().is_some_and(|l| l.is_ok());
        // Closed and opened again during a check: its answers are still coming.
        let coming = self.view.models.of == provider && self.listing.as_ref().is_some_and(|l| l.0 == provider);
        if (known || coming) && !refresh {
            return;
        }
        self.view.models.list = None;
        self.view.models.checking = true;
        self.view.models.of.clone_from(&provider);
        self.view.models.scroll = Default::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let name = provider.clone();
        let reply = ModelReply(Some(tx));
        let spawned = std::thread::Builder::new().name("echo-chat-models".into()).spawn(move || {
            let ids = |list: Vec<ModelInfo>| list.into_iter().map(|m| m.id).collect();
            let current = super::provider::model_of(&settings, &name);
            let list = factory(&name, &settings).and_then(|p| {
                p.available_models_live(refresh, &current, &mut |list| reply.send(Listed::SoFar(ids(list))))
                    .map(ids)
                    .map_err(|e| e.to_string())
            });
            reply.send(Listed::All(list));
        });
        match spawned {
            Ok(_) => self.listing = Some((provider, rx)),
            Err(e) => {
                self.listing = None;
                self.view.models.checking = false;
                self.view.models.list = Some(Err(e.to_string()));
            }
        }
    }

    /// A download ended: a pulled model or installed files must show up.
    pub fn download_finished(&mut self) {
        self.view.models.list = None;
        self.view.models.checking = false;
        self.listing = None;
        if self.view.models_open {
            self.open_models(false);
        }
        if let Some(page) = &mut self.view.settings {
            page.refresh_context();
        }
        self.dirty = true;
    }

    pub(super) fn models_listed(&mut self) {
        let Some((provider, rx)) = &self.listing else { return };
        let ours = *provider == self.view.models.of;
        loop {
            let list = match rx.try_recv() {
                Ok(Listed::SoFar(list)) => {
                    if ours {
                        self.view.models.list = Some(Ok(list));
                        self.dirty = true;
                    }
                    continue;
                }
                Ok(Listed::All(list)) => list,
                Err(TryRecvError::Empty) => return,
                // The worker died: an error, not an endless wait.
                Err(TryRecvError::Disconnected) => Err(tr("The model check stopped. Try again").into()),
            };
            if ours {
                self.view.models.list = Some(list);
                self.view.models.checking = false;
                self.dirty = true;
            }
            self.listing = None;
            return;
        }
    }

    /// The model menu's spinner is on screen and may move.
    pub(super) fn spinner_turns(&self) -> bool {
        // SAFETY: reading our own window's minimized state.
        let iconic = || unsafe { IsIconic(self.hwnd).as_bool() };
        self.visible && self.view.models_open && self.view.models.is_spinning() && !iconic() && animations_enabled()
    }

    pub(super) fn pick_model(&mut self, model: String) -> std::io::Result<()> {
        let provider = self.conversation.answering().to_owned();
        self.save_settings(|s| panels::choose_model(s, &provider, Some(&model)))
    }

    pub(super) fn pick_provider(&mut self, provider: &str) -> std::io::Result<()> {
        self.save_settings(|s| panels::choose_model(s, provider, None))?;
        // The saved default may already be this one while the chat still shows another.
        self.conversation.set_provider(provider);
        Ok(())
    }
}

/// The local date as the weather card shows it.
fn today() -> String {
    let (now, zone) = clock();
    let days = ((now / 1_000_000_000) as i64 + zone).div_euclid(86_400);
    // Days since 1970-01-01 to a Gregorian date (H. Hinnant's civil_from_days).
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{month:02}-{day:02}", yoe + era * 400 + i64::from(month <= 2))
}
