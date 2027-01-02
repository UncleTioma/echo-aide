//! Carries out widget effects. Slow ones run on their own thread and report back through a channel.

use crate::shell::{
    bar_sources::crypto_wanted,
    weather::forecast_key,
    workflow_exec::{self, ExecEvent},
};
use echo_brain::{
    feeds::{
        cache::Feed,
        currency, news,
        rates::{self, Endpoints},
        shared::{self, Got, Policy, SharedFeeds},
        weather,
    },
    http::{CancelToken, HttpClient, HttpConfig},
};
use echo_core::{
    bar_faces::age_text,
    commands::plan::ExecPlan,
    i18n::{self, tr},
    projects::launcher::ProjectLauncher,
    settings::Settings,
    settings_store,
    widgets::{
        format_money, normalize_news_topic, password, Effect, FileRow, FlowRow, Hardware, NewsArticle, NewsData,
        ProjectRow, RateRow, Rates, Update, Weather,
    },
    workflows::WorkflowService,
};
use echo_platform::{
    bar_metrics,
    exec::{self, AbortHandle, ExecSpec},
    uiloop::{self, Event},
    warn,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// A timer the app's own timer list must hear about, so it rings.
#[derive(Clone, Debug, PartialEq)]
pub enum TimerRequest {
    Start { total_sec: u64, title: String, is_remind: bool, created_ms: i64 },
    Cancel { ends_ms: i64 },
}

/// The part that leaves the process; tests put a fake here.
pub trait Backend: Send + Sync {
    fn run(&self, effect: Effect, abort: &AbortHandle, emit: &dyn Fn(Update));
    fn run_with_confirm(
        &self,
        effect: Effect,
        abort: &AbortHandle,
        _confirm_rx: Option<&Receiver<bool>>,
        emit: &dyn Fn(Update),
    ) {
        self.run(effect, abort, emit);
    }
}

pub struct Runner {
    backend: Arc<dyn Backend>,
    tx: Sender<(String, Update)>,
    rx: Receiver<(String, Update)>,
    aborts: HashMap<String, AbortHandle>,
    confirms: HashMap<String, Sender<bool>>,
    pub timers: Vec<TimerRequest>,
}

impl Runner {
    /// Reads the settings again for every effect, so changes apply at once.
    pub fn reloading(dir: &Path) -> Self {
        Self::new(Arc::new(SystemBackend { dir: dir.to_owned(), fixed: None }))
    }

    pub fn new(backend: Arc<dyn Backend>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { backend, tx, rx, aborts: HashMap::new(), confirms: HashMap::new(), timers: Vec::new() }
    }

    /// `id` names the widget the results belong to.
    pub fn perform(&mut self, id: &str, effect: Effect) {
        match effect {
            Effect::StartTimer { total_sec, title, is_remind, created_ms } => {
                self.timers.push(TimerRequest::Start { total_sec, title, is_remind, created_ms });
                uiloop::post(Event::WorkerReady);
            }
            Effect::CancelTimer { ends_ms } => {
                self.timers.push(TimerRequest::Cancel { ends_ms });
                uiloop::post(Event::WorkerReady);
            }
            Effect::Abort => {
                self.confirms.remove(id);
                if let Some(abort) = self.aborts.get(id) {
                    abort.abort();
                }
            }
            Effect::ConfirmWorkflow(approved) => {
                if let Some(tx) = self.confirms.get(id) {
                    let _ = tx.send(approved);
                }
            }
            Effect::Copy(text) => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    if let Err(e) = echo_platform::screen::set_clipboard_text(&text) {
                        warn!("widget copy: {e}");
                    }
                }
            }
            Effect::CopySecret(text) => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    if let Err(e) = echo_platform::screen::set_private_text(&text) {
                        warn!("widget copy: {e}");
                    }
                }
            }
            Effect::Launch { target, args } => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    if let Err(e) = echo_platform::launcher::open(&target, &args, None, false) {
                        warn!("widget launch: {e}");
                    }
                }
            }
            Effect::Open(path) => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    if let Err(e) = echo_platform::launcher::open(&path, "", None, false) {
                        warn!("widget open: {e}");
                    }
                }
            }
            Effect::Reveal(path) => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    if let Err(e) = echo_platform::launcher::reveal(&path) {
                        warn!("widget reveal: {e}");
                    }
                }
            }
            effect => {
                let abort = AbortHandle::new();
                self.aborts.insert(id.to_string(), abort.clone());
                let confirm_rx = if matches!(effect, Effect::RunWorkflow(_)) {
                    let (ctx, crx) = mpsc::channel();
                    self.confirms.insert(id.to_string(), ctx);
                    Some(crx)
                } else {
                    None
                };
                let (backend, tx, id) = (self.backend.clone(), self.tx.clone(), id.to_string());
                let spawned = std::thread::Builder::new().name("echo-widget".into()).spawn(move || {
                    backend.run_with_confirm(effect, &abort, confirm_rx.as_ref(), &|update| {
                        if tx.send((id.clone(), update)).is_ok() {
                            uiloop::post(Event::WorkerReady);
                        }
                    });
                });
                if let Err(e) = spawned {
                    warn!("widget: cannot start the work: {e}");
                }
            }
        }
    }

    pub fn poll(&mut self) -> Vec<(String, Update)> {
        let out: Vec<_> = self.rx.try_iter().collect();
        for (id, update) in &out {
            if matches!(update, Update::WorkflowDone(_)) {
                self.confirms.remove(id);
            }
        }
        out
    }
}

impl Drop for Runner {
    /// Running commands end with their owner.
    fn drop(&mut self) {
        self.aborts.values().for_each(AbortHandle::abort);
    }
}

struct SystemBackend {
    dir: PathBuf,
    /// `None`: read the settings file each time.
    fixed: Option<Settings>,
}

fn client() -> HttpClient {
    HttpClient::new(&HttpConfig {
        connect_timeout: Duration::from_secs(3),
        idle_timeout: Duration::from_secs(5),
        total_timeout: Some(Duration::from_secs(8)),
        ..HttpConfig::default()
    })
}

struct BrainRawGet;

impl news::RawGet for BrainRawGet {
    fn get(&self, client: &HttpClient, url: &str) -> echo_brain::feeds::Result<Vec<u8>> {
        client.get_bytes(url, &[])
    }
}

const DAY: u64 = 86_400;

/// The articles of `topic`, shared by the bar, the chat's panel and `/news`.
pub(crate) fn news_feed(dir: &Path, topic: &str, lang: &str, force: bool) -> Result<Got<Vec<news::Article>>, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let client = client();
    let sources = news::sources(topic, lang);
    let policy = Policy { ttl: Feed::News.ttl(), keep: 7 * DAY };
    let got = shared::in_dir(dir)
        .get(&format!("news-{lang}-{topic}"), policy, &[], force, &CancelToken::new(), |_| {
            news::fetch_news(&client, &BrainRawGet, &sources, topic, lang, now as i64)
        })
        .map_err(|f| f.error.to_string())?;
    if let Some(e) = &got.failed {
        warn!("news: {e}");
    }
    Ok(got)
}

/// A converter's answer; an old one says in its note how old.
fn rates_for(
    s: &Settings,
    feeds: &SharedFeeds,
    ends: &Endpoints,
    crypto: bool,
    amount: f64,
    from: &str,
    to: &str,
) -> Result<Rates, String> {
    let config = currency::Config::new(
        &s.currency_provider,
        &s.currency_base,
        &s.currency_quote,
        &s.crypto_coin,
        &s.crypto_quote,
    );
    let (from, to) = config.pair(from, to, crypto);
    let client = client();
    let cancel = CancelToken::new();
    let text = |e: echo_brain::http::HttpError| e.to_string();
    let noted = |source: String, stale: bool, age: u64| {
        if stale {
            format!("{source} · {}", age_text(age))
        } else {
            source
        }
    };
    if crypto {
        let (symbols, quotes) = crypto_wanted(s, &from, &to);
        let (coins, cached) =
            rates::crypto(feeds, &client, ends, &symbols, &quotes, false, &cancel).map_err(|f| text(f.error))?;
        if let Some(e) = &cached.failed {
            warn!("crypto rates: {e}");
        }
        let data = &cached.value;
        let got = currency::convert_crypto(data, amount, &from, &to, &[]).map_err(text)?;
        let order = if s.crypto_coins.is_empty() {
            currency::CRYPTO_ORDER.iter().map(|c| (*c).to_string()).collect()
        } else {
            s.crypto_coins.clone()
        };
        let list: Vec<_> = currency::main_cryptos_for(data, &from, &to, &coins, &order).into_iter().take(6).collect();
        let rows = list
            .iter()
            .map(|r| (r.symbol.clone(), format!("{} {}", format_money(r.price_quote), r.quote_currency)))
            .collect();
        let items = list
            .into_iter()
            .map(|r| RateRow {
                code: r.symbol,
                rate: r.price_quote,
                quote: r.quote_currency,
                buy: None,
                sell: None,
                change_24h: Some(r.change_24h_percent),
            })
            .collect();
        Ok(Rates {
            headline: format!("{} {} = {} {}", format_money(got.amount), got.from, format_money(got.result), got.to),
            note: noted(got.source, cached.stale, cached.age),
            date: format!("{:+.2}% / 24h", got.change_24h_percent),
            amount: got.amount,
            from: got.from,
            to: got.to,
            rows,
            items,
        })
    } else {
        let cached = rates::fiat(feeds, &client, ends, &config.provider, &from, &cancel).map_err(|f| text(f.error))?;
        if let Some(e) = &cached.failed {
            warn!("currency rates: {e}");
        }
        let data = &cached.value;
        let got = currency::convert(data, amount, &from, &to).map_err(text)?;
        let mut rows = Vec::new();
        if from == config.base && to == config.quote && !s.currency_pairs.is_empty() {
            for pair in s.currency_pairs.iter().take(6) {
                let Some((b, q)) = pair.split_once('/') else { continue };
                let conv = if b == from || config.provider != "any" {
                    currency::convert(data, 1.0, b, q).ok()
                } else {
                    let other = rates::fiat(feeds, &client, ends, &config.provider, b, &cancel).ok();
                    other.and_then(|d| currency::convert(&d.value, 1.0, b, q).ok())
                };
                if let Some(c) = conv {
                    rows.push((pair.clone(), format!("{} {q}", format_money(c.result))));
                }
            }
        }
        let list: Vec<_> = got.main_rates.iter().take(6).collect();
        if rows.is_empty() {
            rows = list.iter().map(|r| (r.code.clone(), format!("{} {}", format_money(r.rate), got.to))).collect();
        }
        let items = list
            .into_iter()
            .map(|r| RateRow {
                code: r.code.clone(),
                rate: r.rate,
                quote: got.to.clone(),
                buy: r.cash_rate.as_ref().map(|c| c.buy),
                sell: r.cash_rate.as_ref().map(|c| c.sell),
                change_24h: None,
            })
            .collect();
        Ok(Rates {
            headline: format!("{} {} = {} {}", format_money(got.amount), got.from, format_money(got.result), got.to),
            note: noted(got.source, cached.stale, cached.age),
            date: got.date,
            amount: got.amount,
            from: got.from,
            to: got.to,
            rows,
            items,
        })
    }
}

fn interleave_articles(articles: Vec<news::Article>) -> Vec<NewsArticle> {
    let mut by_source: Vec<(String, Vec<NewsArticle>)> = Vec::new();
    for article in articles {
        if !(article.link.starts_with("https://") || article.link.starts_with("http://")) {
            continue;
        }
        let item = NewsArticle {
            title: article.title,
            link: article.link,
            source: article.source.clone(),
            pub_date: article.pub_date,
            description: article.description,
        };
        if let Some((_, group)) = by_source.iter_mut().find(|(s, _)| *s == article.source) {
            group.push(item);
        } else {
            by_source.push((article.source, vec![item]));
        }
    }
    let mut out = Vec::new();
    let mut index = 0;
    loop {
        let mut added = false;
        for (_, group) in &by_source {
            if let Some(item) = group.get(index) {
                out.push(item.clone());
                added = true;
            }
        }
        if !added || out.len() >= 12 {
            break;
        }
        index += 1;
    }
    out
}

impl SystemBackend {
    fn settings(&self) -> Settings {
        self.fixed.clone().unwrap_or_else(|| settings_store::load(&self.dir).0)
    }

    fn rates(&self, crypto: bool, amount: f64, from: &str, to: &str) -> Result<Rates, String> {
        let feeds = shared::in_dir(&self.dir);
        rates_for(&self.settings(), &feeds, &Endpoints::default(), crypto, amount, from, to)
    }

    fn news(&self, topic: &str, force: bool) -> Result<NewsData, String> {
        let topic = normalize_news_topic(topic);
        let lang = match self.settings().news_language.as_str() {
            "uk" => "uk",
            "en" => "en",
            _ if i18n::language() == i18n::Language::Uk => "uk",
            _ => "en",
        };
        let got = news_feed(&self.dir, &topic, lang, force)?;
        Ok(NewsData { topic, stale: got.stale, articles: interleave_articles(got.value) })
    }

    fn password(
        &self,
        mode: password::PassMode,
        pass_opts: &password::PasswordOptions,
        phrase_opts: &password::PassphraseOptions,
    ) -> Result<String, String> {
        for _ in 0..4 {
            let Some(bytes) = bar_metrics::random_bytes::<256>() else {
                return Err(tr("Unavailable").into());
            };
            let generated = match mode {
                password::PassMode::Password => password::generate_password(&bytes, pass_opts),
                password::PassMode::Passphrase => password::generate_passphrase(&bytes, phrase_opts),
            };
            if let Some(pw) = generated {
                return Ok(pw);
            }
        }
        Err(tr("Unavailable").into())
    }

    fn weather(&self, city: Option<String>) -> Result<Weather, String> {
        let s = self.settings();
        let city = city.unwrap_or(s.default_city);
        let lang = if i18n::language() == i18n::Language::Uk { "uk" } else { "en" };
        let client = client();
        // The bar's cache: one forecast serves both.
        let key = forecast_key(&city, &s.weather_units, lang);
        let policy = Policy { ttl: Feed::Weather.ttl(), keep: DAY / 4 };
        let got = shared::in_dir(&self.dir)
            .get(&key, policy, &[], false, &CancelToken::new(), |_| {
                let coords = match weather::builtin_city(&city) {
                    Some(c) => c,
                    None => weather::resolve_coordinates(
                        &client,
                        weather::GEOCODING_URL,
                        &mut Default::default(),
                        &city,
                        lang,
                    )?,
                };
                weather::fetch_forecast_with_units(
                    &client,
                    weather::FORECAST_URL,
                    &coords,
                    "today",
                    lang,
                    &s.weather_units,
                )
            })
            .map_err(|f| f.error.to_string())?;
        if let Some(e) = &got.failed {
            warn!("weather: {e}");
        }
        let age = got.stale.then(|| age_text(got.age));
        let d = got.value;
        Ok(Weather {
            sky: d.sky,
            hourly: d
                .hourly
                .into_iter()
                .map(|h| echo_core::hub::Hour { time: h.time, temp: h.temp, code: h.code, is_day: h.is_day })
                .collect(),
            city: d.city,
            temp: d.temp,
            min: d.temp_min,
            max: d.temp_max,
            condition: match age {
                Some(age) => format!("{} · {age}", d.condition),
                None => d.condition,
            },
            wind: d.wind_speed,
            humidity: d.humidity,
        })
    }

    fn files(&self, query: &str) -> Result<Vec<FileRow>, String> {
        // Dropped after the search, so the snapshot does not stay in memory.
        let service = file_index(&self.dir);
        let mut found = service.search(&[query.trim()]);
        if service.is_scanning() {
            service.wait();
            found = found.or_else(|| service.search(&[query.trim()]));
        }
        let found = found.ok_or_else(|| tr("The file index is not ready.").to_string())?;
        Ok(found.into_iter().take(8).map(|f| FileRow { name: f.name, path: f.path }).collect())
    }

    fn projects(&self) -> Vec<ProjectRow> {
        let s = &self.settings();
        let mut launcher = ProjectLauncher::new(Some(&self.dir), &*s.project_roots, &*s.preferred_ide);
        launcher
            .refresh()
            .iter()
            .map(|p| ProjectRow { name: p.name.clone(), path: p.path.clone(), kind: p.project_type.clone() })
            .collect()
    }

    fn flows(&self) -> Vec<FlowRow> {
        WorkflowService::in_data_dir(&self.dir)
            .get_workflows()
            .into_iter()
            .map(|w| FlowRow { alias: w.alias, name: w.name, description: w.description })
            .collect()
    }

    fn workflow(
        &self,
        alias: &str,
        abort: &AbortHandle,
        confirm_rx: Option<&Receiver<bool>>,
        emit: &dyn Fn(Update),
    ) -> Result<String, String> {
        workflow_exec::run_alias_by_name(&self.dir, alias, abort, confirm_rx, &mut |ev| match ev {
            ExecEvent::Progress(p) => emit(Update::WorkflowProgress(p.text)),
            ExecEvent::Confirm(c) => emit(Update::WorkflowConfirm(c)),
        })
    }
}

/// Runs argv only; `emit` gets every output line.
fn execute(plan: &ExecPlan, abort: &AbortHandle, emit: &mut dyn FnMut(&str)) -> std::io::Result<exec::ExecOutcome> {
    let mut spec = ExecSpec::new(plan.program.clone(), plan.args.clone());
    spec.line_filter = plan.line_filter.clone();
    exec::run(&spec, abort, &mut |line| emit(&line.text))
}

impl Backend for SystemBackend {
    fn run(&self, effect: Effect, abort: &AbortHandle, emit: &dyn Fn(Update)) {
        self.run_with_confirm(effect, abort, None, emit);
    }

    fn run_with_confirm(
        &self,
        effect: Effect,
        abort: &AbortHandle,
        confirm_rx: Option<&Receiver<bool>>,
        emit: &dyn Fn(Update),
    ) {
        match effect {
            Effect::Rates { crypto, amount, from, to } => {
                emit(Update::Rates(self.rates(crypto, amount, &from, &to)));
            }
            Effect::Weather(city) => emit(Update::Weather(self.weather(city))),
            Effect::Geocode(query) => {
                let cancel = echo_brain::http::CancelToken::new();
                if abort.is_aborted() {
                    cancel.cancel();
                }
                emit(Update::Geocode(crate::shell::widgets::map::geocode_blocking(&query, &cancel)));
            }
            Effect::News { topic, force } => emit(Update::News(self.news(&topic, force))),
            Effect::GeneratePassword { mode, pass_opts, phrase_opts } => {
                emit(Update::Password(self.password(mode, &pass_opts, &phrase_opts)));
            }
            Effect::Files(query) => emit(Update::Files(self.files(&query))),
            Effect::Hardware => {
                let s = echo_platform::hardware::sample(Duration::from_millis(400));
                emit(Update::Hardware(Ok(Hardware {
                    cpu: s.cpu,
                    ram_used_gb: s.ram_used_gb,
                    ram_total_gb: s.ram_total_gb,
                    disks: s.disks,
                })));
            }
            Effect::OpenProject(path) => {
                if std::env::var_os("ECHO_TEST").is_none() {
                    let s = self.settings();
                    let mut launcher = ProjectLauncher::new(Some(&self.dir), &*s.project_roots, &*s.preferred_ide);
                    let ides = echo_platform::scan::installed_ides();
                    let proj = echo_core::projects::ProjectInfo {
                        name: String::new(),
                        path,
                        project_type: String::new(),
                        last_opened: None,
                    };
                    let plan = launcher.plan_launch(proj, None, &ides, &[], "");
                    let target = plan.exec_path.as_deref().unwrap_or(&plan.fallback_target);
                    let raw_arg = plan.args.first().map(String::as_str).unwrap_or("");
                    let arg = if raw_arg.contains(' ') && !raw_arg.starts_with('"') {
                        format!("\"{raw_arg}\"")
                    } else {
                        raw_arg.to_string()
                    };
                    if let Err(e) = echo_platform::launcher::open(target, &arg, None, false) {
                        warn!("widget open project: {e}");
                        emit(Update::RunFailed(e.to_string()));
                    }
                }
            }
            Effect::Projects => emit(Update::Projects(Ok(self.projects()))),
            Effect::Workflows => emit(Update::Workflows(Ok(self.flows()))),
            Effect::RunWorkflow(alias) => emit(Update::WorkflowDone(self.workflow(&alias, abort, confirm_rx, emit))),
            Effect::Run(plan) => match execute(&plan, abort, &mut |line| emit(Update::Line(line.to_string()))) {
                Ok(done) => emit(Update::Exit { code: done.exit_code, stopped: done.status != exec::ExecStatus::Done }),
                Err(e) => emit(Update::RunFailed(e.to_string())),
            },
            Effect::SpeedTest { confirmed } => {
                crate::shell::speedtest::app().run_in_card(&self.dir, confirmed, &|| abort.is_aborted(), emit);
            }
            // The rest is done by `Runner` itself.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Fake;
    impl Backend for Fake {
        fn run(&self, effect: Effect, _abort: &AbortHandle, emit: &dyn Fn(Update)) {
            if let Effect::Run(plan) = effect {
                emit(Update::Line(plan.program));
                emit(Update::Exit { code: 0, stopped: false });
            }
        }
    }

    #[test]
    fn work_reports_back_and_timers_go_to_the_app() {
        let mut runner = Runner::new(Arc::new(Fake));
        let plan = ExecPlan { program: "fake".into(), args: vec![], line_filter: None };
        runner.perform("a", Effect::Run(plan));
        runner.perform("b", Effect::CancelTimer { ends_ms: 7 });
        assert_eq!(runner.timers, [TimerRequest::Cancel { ends_ms: 7 }]);
        let started = Instant::now();
        let mut got = Vec::new();
        while got.len() < 2 {
            assert!(started.elapsed() < Duration::from_secs(5), "no updates");
            std::thread::sleep(Duration::from_millis(5));
            got.extend(runner.poll());
        }
        assert_eq!(got[0], ("a".into(), Update::Line("fake".into())));
    }

    struct ConfirmFake;
    impl Backend for ConfirmFake {
        fn run(&self, _: Effect, _: &AbortHandle, _: &dyn Fn(Update)) {}
        fn run_with_confirm(
            &self,
            effect: Effect,
            abort: &AbortHandle,
            confirm_rx: Option<&Receiver<bool>>,
            emit: &dyn Fn(Update),
        ) {
            if let Effect::RunWorkflow(alias) = effect {
                emit(Update::WorkflowProgress("Step 1 of 2: ask".into()));
                emit(Update::WorkflowConfirm(echo_core::widgets::WorkflowConfirmPrompt {
                    step: 1,
                    total: 2,
                    step_label: "ask".into(),
                    prompt: "Continue?".into(),
                    is_command: false,
                }));
                let approved = confirm_rx.is_some_and(|rx| workflow_exec::wait_for_confirm(rx, abort));
                if approved {
                    emit(Update::WorkflowProgress("Step 2 of 2: done".into()));
                    emit(Update::WorkflowDone(Ok(format!("{alias} ok"))));
                } else {
                    emit(Update::WorkflowDone(Err("stopped".into())));
                }
            }
        }
    }

    #[test]
    fn workflow_confirm_pauses_and_resumes_through_runner() {
        let mut runner = Runner::new(Arc::new(ConfirmFake));
        runner.perform("w1", Effect::RunWorkflow("deploy".into()));

        let started = Instant::now();
        let mut saw_confirm = false;
        while !saw_confirm {
            assert!(started.elapsed() < Duration::from_secs(5), "no confirm prompt");
            for (_, update) in runner.poll() {
                if matches!(update, Update::WorkflowConfirm(_)) {
                    saw_confirm = true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        runner.perform("w1", Effect::ConfirmWorkflow(true));
        let mut done = None;
        while done.is_none() {
            assert!(started.elapsed() < Duration::from_secs(5), "workflow did not finish");
            for (_, update) in runner.poll() {
                if let Update::WorkflowDone(res) = update {
                    done = Some(res);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(done, Some(Ok("deploy ok".into())));
    }
}
#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn a_reloading_runner_sees_changed_settings() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.work/runner-{}", std::process::id()));
        let backend = SystemBackend { dir: dir.clone(), fixed: None };
        for city in ["Lviv", "Odesa"] {
            let s = Settings { default_city: city.into(), ..Settings::default() };
            settings_store::save(&dir, &s).unwrap();
            assert_eq!(backend.settings().default_city, city);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// The index behind the chat's file widget and Spotlight.
pub(crate) fn file_index(dir: &std::path::Path) -> echo_platform::scan::files::FileIndexService {
    echo_platform::scan::files::FileIndexService::new(
        dir.join("files.idx"),
        echo_platform::scan::files::default_roots(),
        Vec::new(),
    )
}

#[path = "hub_data.rs"]
mod hub_data;
pub(crate) use hub_data::{hub_cached, hub_cached_for, hub_rates, hub_rates_for};
