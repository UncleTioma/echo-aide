use super::*;
use crate::slash::{run, RunContext};

fn widget(line: &str) -> (Widget, Option<Effect>) {
    let action = run(line, &RunContext::default()).unwrap();
    Widget::from_action(&action, 1_000_000).unwrap()
}

#[test]
fn calculator_needs_no_work() {
    let (w, effect) = widget("/calc 2+3*4");
    assert_eq!(effect, None);
    let card = w.card(0);
    assert_eq!(card.hero, "14");
    assert!(matches!(&card.buttons[0].1, Cmd::Copy(t) if t == "14"));
}

#[test]
fn async_widgets_load_fail_and_refresh() {
    let (mut w, effect) = widget("/currency 100 usd uah");
    assert!(matches!(effect, Some(Effect::Rates { crypto: false, .. })));
    assert!(w.is_pending());
    w.apply(Update::Weather(Err("wrong kind".into())));
    assert!(w.is_pending());
    w.apply(Update::Rates(Err("offline".into())));
    assert_eq!(w.card(0).note, "offline");
    assert!(w.press(&Cmd::Refresh, 0).is_some());
    let rates = Rates { headline: "100 USD = 4100 UAH".into(), ..Rates::default() };
    w.apply(Update::Rates(Ok(rates)));
    assert_eq!(w.card(0).hero, "100 USD = 4100 UAH");
}

#[test]
fn only_running_things_tick() {
    let (mut w, _) = widget("/stopwatch start");
    assert!(w.tick_every(1_000_000).is_some());
    assert_eq!(w.card(1_002_500).hero, "00:02.5");
    w.press(&Cmd::Stopwatch(StopwatchOp::Lap), 1_003_000);
    w.press(&Cmd::Stopwatch(StopwatchOp::Pause), 1_004_000);
    assert_eq!(w.tick_every(1_005_000), None);
    assert_eq!(w.card(9_999_999).hero, "00:04.0");
    assert_eq!(w.card(9_999_999).rows.len(), 1);
}

#[test]
fn timer_counts_down_and_cancels() {
    let (mut w, effect) = widget("/timer 5m tea");
    assert!(matches!(effect, Some(Effect::StartTimer { total_sec: 300, created_ms: 1_000_000, .. })));
    assert_eq!(w.card(1_000_000).hero, "05:00");
    assert!(w.tick_every(1_000_000).is_some());
    assert_eq!(w.tick_every(1_300_000), None);
    assert_eq!(w.press(&Cmd::CancelTimer, 1_001_000), Some(Effect::CancelTimer { ends_ms: 1_300_000 }));
    assert_eq!(w.tick_every(1_001_000), None);
}

#[test]
fn terminal_runs_only_on_request_and_never_from_disk() {
    let plan = ExecPlan { program: "fake".into(), args: vec![], line_filter: None };
    let mut w = Widget::Terminal { command: "fake".into(), lines: vec![], status: TermStatus::Ready, plan: Some(plan) };
    assert!(matches!(w.press(&Cmd::Run, 0), Some(Effect::Run(_))));
    assert_eq!(w.press(&Cmd::Run, 0), None);
    w.apply(Update::Line("hi".into()));
    let mut saved: Widget = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
    saved.settle();
    assert_eq!(saved.press(&Cmd::Run, 0), None);
    assert!(saved.card(0).buttons.iter().all(|(_, c)| *c != Cmd::Run));
    w.apply(Update::Exit { code: 2, stopped: false });
    assert!(w.summary(0).contains('2'));
}

#[test]
fn workflow_runs_one_at_a_time_and_other_actions_are_not_widgets() {
    let mut w = Widget::Workflow { flows: Load::Ready(vec![]), run: None, progress: None, confirm: None };
    assert!(w.press(&Cmd::RunWorkflow("a".into()), 0).is_some());
    assert_eq!(w.press(&Cmd::RunWorkflow("b".into()), 0), None);
    w.apply(Update::WorkflowProgress("Step 1 of 2: Open".into()));
    assert_eq!(w.card(0).note, "a: Step 1 of 2: Open");
    w.apply(Update::WorkflowConfirm(WorkflowConfirmPrompt {
        step: 2,
        total: 2,
        step_label: "Clean".into(),
        prompt: "Proceed?".into(),
        is_command: false,
    }));
    let card = w.card(0);
    assert!(card.note.contains("Confirmation required"));
    assert_eq!(card.rows[0].label, "Proceed?");
    assert_eq!(
        card.buttons,
        vec![("Continue".into(), Cmd::ConfirmWorkflow(true)), ("Cancel".into(), Cmd::ConfirmWorkflow(false))]
    );
    assert_eq!(w.press(&Cmd::ConfirmWorkflow(false), 0), Some(Effect::ConfirmWorkflow(false)));
    w.apply(Update::WorkflowDone(Ok("ok".into())));
    assert_eq!(w.card(0).note, "a: ok");
    assert!(Widget::from_action(&Action::OpenTerminal, 0).is_none());
}

#[test]
fn currency_shows_date_buy_sell_and_selects_base_on_click() {
    let mut w = Widget::Currency {
        crypto: false,
        query: (100.0, "USD".into(), "UAH".into()),
        state: Load::Ready(Rates {
            headline: "100.00 USD = 4150.00 UAH".into(),
            note: "NBU / PrivatBank".into(),
            date: "26.12.2026".into(),
            amount: 100.0,
            from: "USD".into(),
            to: "UAH".into(),
            rows: Vec::new(),
            items: vec![
                RateRow {
                    code: "USD".into(),
                    rate: 41.50,
                    quote: "UAH".into(),
                    buy: Some(41.20),
                    sell: Some(41.80),
                    change_24h: None,
                },
                RateRow {
                    code: "EUR".into(),
                    rate: 44.10,
                    quote: "UAH".into(),
                    buy: Some(43.80),
                    sell: Some(44.50),
                    change_24h: None,
                },
            ],
        }),
    };
    let card = w.card(0);
    assert_eq!(card.date, "26.12.2026");
    assert_eq!(card.rows[0].detail, "B: 41.20  S: 41.80");
    assert!(card.rows[0].selected);
    assert!(!card.rows[1].selected);
    assert_eq!(card.rows[1].click, Some(Cmd::SelectRate("EUR".into())));

    assert_eq!(w.press(&Cmd::SelectRate("EUR".into()), 0), None);
    let card = w.card(0);
    assert_eq!(card.hero, "100.00 EUR = 4410.00 UAH");
    assert!(!card.rows[0].selected);
    assert!(card.rows[1].selected);
}

#[test]
fn ipcalc_is_pure_and_steps_cidr_and_presets() {
    let (mut w, effect) = widget("/ip 192.168.1.42/24");
    assert_eq!(effect, None);
    let card = w.card(0);
    assert_eq!(card.hero, "192.168.1.0/24");
    assert_eq!(card.rows[0].value, "192.168.1.0");
    assert_eq!(card.rows[1].value, "192.168.1.255");
    assert_eq!(card.rows[2].value, "192.168.1.1 — 192.168.1.254");
    assert_eq!(card.rows[5].value, "254 / 256");

    assert_eq!(w.press(&Cmd::IpCidrDelta(2), 0), None);
    assert_eq!(w.card(0).hero, "192.168.1.0/26");

    assert_eq!(w.press(&Cmd::IpPreset("10.10.10.1/30".into()), 0), None);
    assert_eq!(w.card(0).hero, "10.10.10.0/30");

    let (bad, _) = widget("/ip invalid");
    assert!(bad.card(0).hero.is_empty());
    assert!(bad.card(0).note.contains("Invalid"));
}

#[test]
fn news_loads_switches_topics_and_settles() {
    let (mut w, effect) = widget("/news ai");
    assert_eq!(effect, Some(Effect::News { topic: "ai".into(), force: false }));
    assert!(w.is_pending());
    w.apply(Update::News(Ok(NewsData {
        topic: "ai".into(),
        stale: false,
        articles: vec![NewsArticle {
            title: "Hello AI".into(),
            link: "https://example.com/ai".into(),
            source: "OpenAI".into(),
            pub_date: "1h ago".into(),
            description: String::new(),
        }],
    })));
    assert!(!w.is_pending());
    let card = w.card(0);
    assert_eq!(card.rows.len(), 1);
    assert_eq!(card.rows[0].actions[0].1, Cmd::Open("https://example.com/ai".into()));

    assert_eq!(
        w.press(&Cmd::NewsTopic("science".into()), 0),
        Some(Effect::News { topic: "science".into(), force: false })
    );
    assert!(w.is_pending());
    w.settle();
    assert!(!w.is_pending());
    assert_eq!(w.card(0).note, "Interrupted");
}

#[test]
fn password_generates_tracks_history_and_switches_presets() {
    let (mut w, effect) = widget("/pass 20");
    assert!(matches!(
        effect,
        Some(Effect::GeneratePassword { mode: password::PassMode::Password, pass_opts, .. }) if pass_opts.length == 20
    ));
    assert!(w.is_pending());
    w.apply(Update::Password(Ok("first-pw".into())));
    assert_eq!(w.card(0).hero, "first-pw");
    assert!(w.card(0).rows.is_empty());

    assert!(matches!(
        w.press(&Cmd::PasswordPreset(password::PassPreset::Pin), 0),
        Some(Effect::GeneratePassword { pass_opts, .. }) if pass_opts.length == 6 && !pass_opts.uppercase
    ));
    w.apply(Update::Password(Ok("123456".into())));
    let card = w.card(0);
    assert_eq!(card.hero, "123456");
    assert_eq!(card.rows.len(), 1);
    assert_eq!(card.rows[0].label, "first-pw");
    assert_eq!(card.rows[0].actions[0].1, Cmd::Copy("first-pw".into()));

    assert!(matches!(
        w.press(&Cmd::PasswordMode(password::PassMode::Passphrase), 0),
        Some(Effect::GeneratePassword { mode: password::PassMode::Passphrase, .. })
    ));
}

#[test]
fn map_and_sudoku_widgets_work_and_settle() {
    let (mut w, effect) = widget("/map Lviv");
    assert_eq!(effect, Some(Effect::Geocode("Lviv".into())));
    assert!(w.is_pending());
    w.apply(Update::Geocode(Ok(Some(map::MapLocation {
        lat: 49.8397,
        lon: 24.0297,
        display_name: "Lviv, Ukraine".into(),
    }))));
    assert!(!w.is_pending());
    let card = w.card(0);
    assert_eq!(card.hero, "Lviv, Ukraine");
    assert_eq!(card.note, "49.8397, 24.0297");
    assert!(card.buttons.iter().any(|(_, c)| *c == Cmd::OpenTab("map".into())));
    assert!(card.buttons.iter().any(|(_, c)| matches!(c, Cmd::Open(u) if u.contains("49.839700"))));

    assert_eq!(w.tab_command("map"), "/map Lviv");

    let (default_map, effect) = widget("/map");
    assert_eq!(effect, None);
    assert_eq!(default_map.card(0).hero, "Kyiv, Ukraine");

    let (sudoku, effect) = widget("/sudoku");
    assert_eq!(effect, None);
    let sc = sudoku.card(0);
    assert_eq!(sc.title, "Sudoku");
    assert!(sc.buttons.iter().any(|(_, c)| *c == Cmd::OpenTab("sudoku".into())));
}

#[test]
fn runs_here_only_for_live_work() {
    let (mut watch, _) = widget("/stopwatch start");
    assert!(watch.runs_here());
    watch.press(&Cmd::Stopwatch(StopwatchOp::Pause), 1_001_000);
    assert!(!watch.runs_here());

    let plan = ExecPlan { program: "fake".into(), args: vec![], line_filter: None };
    let mut t = Widget::Terminal { command: "fake".into(), lines: vec![], status: TermStatus::Ready, plan: Some(plan) };
    assert!(!t.runs_here());
    assert!(t.press(&Cmd::Run, 0).is_some());
    assert!(t.runs_here());
    t.apply(Update::Exit { code: 0, stopped: false });
    assert!(!t.runs_here());

    let (currency, _) = widget("/currency 100 usd uah");
    assert!(!currency.runs_here());

    let (timer, _) = widget("/timer 5m tea");
    assert!(!timer.runs_here());

    let (list, _) = widget("/workflows");
    assert!(!list.runs_here());

    let mut flow = Widget::Workflow { flows: Load::Ready(vec![]), run: None, progress: None, confirm: None };
    assert!(!flow.runs_here());
    assert!(flow.press(&Cmd::RunWorkflow("a".into()), 0).is_some());
    assert!(flow.runs_here());
    flow.apply(Update::WorkflowProgress("Step 1 of 2".into()));
    assert!(flow.runs_here());
    flow.apply(Update::WorkflowConfirm(WorkflowConfirmPrompt {
        step: 2,
        total: 2,
        step_label: "Clean".into(),
        prompt: "Proceed?".into(),
        is_command: false,
    }));
    assert!(flow.runs_here());
    assert!(flow.press(&Cmd::ConfirmWorkflow(true), 0).is_some());
    assert!(flow.runs_here());
    flow.apply(Update::WorkflowDone(Ok("ok".into())));
    assert!(!flow.runs_here());
}

#[test]
fn weather_card_rows_include_following_days_when_daily_present() {
    use crate::hub::{Day, SkyData};

    let base = Weather {
        city: "Kyiv".into(),
        temp: 2.0,
        min: -1.0,
        max: 4.0,
        condition: "Cloudy".into(),
        wind: 12.0,
        humidity: 75,
        ..Weather::default()
    };

    let without_daily = Widget::Weather { city: None, state: Load::Ready(base.clone()) };
    let plain = without_daily.card(0);
    assert_eq!(plain.rows.len(), 3);
    assert_eq!(plain.rows[0].label, "Min / max");
    assert_eq!(plain.rows[1].label, "Wind");
    assert_eq!(plain.rows[2].label, "Humidity");

    let daily = (0..9)
        .map(|i| Day { date: format!("2026-12-{:02}", 21 + i), min: -2.0 + i as f64, max: 3.0 + i as f64, code: 0 })
        .collect();
    let with_daily = Widget::Weather {
        city: None,
        state: Load::Ready(Weather { sky: SkyData { daily, ..SkyData::default() }, ..base }),
    };
    let card = with_daily.card(0);
    assert_eq!(card.rows.len(), 10);
    assert_eq!(card.rows[0].label, "Min / max");
    assert_eq!(card.rows[2].label, "Humidity");
    assert_eq!(
        card.rows[3..].iter().map(|r| (r.label.as_str(), r.value.as_str())).collect::<Vec<_>>(),
        vec![
            ("Tue", "-1° / 4°"),
            ("Wed", "0° / 5°"),
            ("Thu", "1° / 6°"),
            ("Fri", "2° / 7°"),
            ("Sat", "3° / 8°"),
            ("Sun", "4° / 9°"),
            ("Mon", "5° / 10°"),
        ]
    );
}

#[test]
fn model_network_commands_wait_for_the_run_button() {
    use crate::commands::{ActionOrigin, CommandsConfig};
    let config = CommandsConfig::builtin();
    for (name, key, value) in [
        ("ping", "target", "example.com"),
        ("tracert", "target", "example.com"),
        ("nslookup", "domain", "example.com"),
        ("curl_head", "url", "https://example.com"),
    ] {
        let args = [(key.into(), value.into())].into_iter().collect();
        for origin in [ActionOrigin::User, ActionOrigin::Model] {
            let valid = config.validate_from(name, &args, origin).unwrap();
            assert_eq!(valid.origin, origin);
            let (mut widget, effect) = Widget::from_action(&crate::slash::Action::Whitelisted(valid), 0).unwrap();
            if origin == ActionOrigin::Model {
                assert_eq!(effect, None);
                assert!(matches!(widget, Widget::Terminal { status: TermStatus::Ready, .. }));
                let card = widget.card(0);
                let (_, cmd) = card.buttons.iter().find(|(_, cmd)| *cmd == Cmd::Run).unwrap();
                assert!(matches!(widget.press(cmd, 0), Some(Effect::Run(_))));
            } else {
                assert!(matches!(effect, Some(Effect::Run(_))));
            }
        }
    }
    let args = [("port".into(), "8080".into())].into_iter().collect();
    assert!(!config.validate_from("netstat_port", &args, ActionOrigin::Model).unwrap().requires_confirm);
}

#[test]
fn model_launch_cards_authorize_only_the_displayed_destination() {
    use crate::commands::{ActionOrigin, CommandsConfig};
    let config = CommandsConfig::builtin();
    let url = format!("https://example.com/{}", "a".repeat(1800));
    for (name, args, target, cli) in [
        ("browser", [("url".into(), url.clone())].into_iter().collect(), url.clone(), String::new()),
        (
            "rdp",
            [("host".into(), "::1".into()), ("username".into(), "DOMAIN\\user".into())].into_iter().collect(),
            "mstsc.exe".into(),
            "/v:[::1] /u:DOMAIN\\user".into(),
        ),
    ] {
        let valid = config.validate_from(name, &args, ActionOrigin::Model).unwrap();
        let (mut widget, effect) = Widget::from_action(&crate::slash::Action::Whitelisted(valid), 0).unwrap();
        assert_eq!(effect, None);
        let card = widget.card(0);
        assert!(card.full_mono);
        assert_eq!(card.mono.join(""), if name == "browser" { url.clone() } else { format!("{target} {cli}") });
        let mut saved: Widget = serde_json::from_str(&serde_json::to_string(&widget).unwrap()).unwrap();
        assert_eq!(saved.press(&Cmd::ConfirmLaunch, 0), None);
        assert!(saved.card(0).buttons.is_empty());
        let (_, cmd) = card.buttons.first().unwrap();
        assert_eq!(widget.press(cmd, 0), Some(Effect::Launch { target, args: cli }));
        assert_eq!(widget.press(cmd, 0), None);
    }
}
