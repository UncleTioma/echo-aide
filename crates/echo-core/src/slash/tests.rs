use super::*;
use crate::commands::timer_parse::LocalClock;
use crate::commands::{Action as WhitelistAction, CommandsConfig};
use std::collections::HashMap;

const NOON: LocalClock = LocalClock { unix_ms: 1_700_000_000_000, ms_of_day: 12 * 3_600_000 };

#[test]
fn parse_input_go_table() {
    for (input, expected_cmd, expected_run) in [
        ("/echo ping 8.8.8.8", "ping 8.8.8.8", false),
        ("/echo weather", "weather", false),
        ("/weather", "weather", false),
        ("/echo chrome.exe", "chrome.exe", true),
        ("/echo wt", "wt", false),
        ("/echo settings", "settings", false),
        ("  /  ", "", false),
        ("/echo", "", false),
        ("start notepad", "start notepad", true),
    ] {
        let (cmd, is_run) = parse_input(input);
        assert_eq!(cmd, expected_cmd, "input {input:?}");
        assert_eq!(is_run, expected_run, "input {input:?}");
    }
}

#[test]
fn canonicalize_command_go_table() {
    for (input, want) in [
        ("погода Львів", "weather Львів"),
        ("Погода", "weather"),
        ("таймер 5m чай", "timer 5m чай"),
        ("weather", "weather"),
        ("eth", "crypto eth"),
        ("btc 0.5 usd", "crypto btc 0.5 usd"),
        ("крипта 2 eth", "crypto 2 eth"),
        ("steam", "steam"),
        ("ping google.com", "ping google.com"),
    ] {
        assert_eq!(canonicalize_command(input), want, "input {input:?}");
    }
}

#[test]
fn catalog_includes_map_and_sudoku() {
    let items = default_catalog();
    assert!(items.iter().any(|c| c.name == "/map"));
    assert!(items.iter().any(|c| c.name == "/sudoku"));
    assert_eq!(canonical_builtin("map"), Some("map"));
    assert_eq!(canonical_builtin("мапа"), Some("map"));
    assert_eq!(canonical_builtin("sudoku"), Some("sudoku"));
    assert_eq!(canonical_builtin("судоку"), Some("sudoku"));
    assert!(builtin_names().contains(&"map"));
    assert!(builtin_names().contains(&"sudoku"));
}

#[test]
fn catalog_get_commands_go_parity() {
    let cfg = CommandsConfig::parse(
        r#"{"commands":{
            "custom_task":{"cmd":"echo {target}","params":{"target":"string"}},
            "optional":{"cmd":"echo {target}","params":{"target?":"string"}},
            "custom_widget":{"cmd":"internal_widget","params":{}}
        }}"#,
    )
    .unwrap();
    let items = full_catalog(Some(&cfg), CatalogExtras::default());
    let mut by_name = HashMap::new();
    for item in items {
        assert!(!item.name.starts_with("/echo"), "legacy catalog name: {}", item.name);
        assert!(by_name.insert(item.name.clone(), item).is_none(), "duplicate command");
    }
    for name in ["/custom_task", "/weather", "/wt", "/calc"] {
        assert!(by_name.contains_key(name), "missing {name}");
    }
    assert_eq!(by_name["/weather"].category, Category::Widget);
    assert!(by_name["/weather"].aliases.iter().any(|k| k == "погода"));
    assert!(by_name["/timer"].requires_args);
    assert!(by_name["/custom_task"].requires_args);
    assert!(!by_name["/optional"].requires_args);
    assert_eq!(by_name["/custom_task"].category, Category::Terminal);
    assert_eq!(by_name["/custom_widget"].category, Category::Widget);
    assert_eq!(by_name["/calc"].category, Category::Widget);
    assert!(by_name["/calc"].aliases.iter().any(|k| k == "калькулятор"));
}

#[test]
fn aliases_by_slug_go_parity() {
    let apps = vec![
        AppItem { slug: "steam".into(), name: "Steam".into(), ..Default::default() },
        AppItem { slug: "word".into(), name: "Word".into(), exec_path: "winword".into(), ..Default::default() },
    ];
    let aliases = aliases_by_slug(&apps, &[]);
    assert_eq!(aliases.get("steam").cloned().unwrap_or_default(), vec!["стим", "стім"]);

    let apps_winword = vec![
        AppItem { slug: "steam".into(), name: "Steam".into(), ..Default::default() },
        AppItem {
            slug: "word".into(),
            name: "Microsoft Word".into(),
            exec_path: r"C:\Office\WINWORD.EXE".into(),
            ..Default::default()
        },
    ];
    let reverse = aliases_by_slug(&apps_winword, &[("office".into(), "Microsoft Word".into())]);
    let word_aliases = reverse.get("word").cloned().unwrap_or_default();
    assert!(word_aliases.iter().any(|a| a == "office"), "{word_aliases:?}");
    assert!(word_aliases.iter().any(|a| a == "microsoft word"), "{word_aliases:?}");
}

#[test]
fn synonyms_and_legacy_go_parity() {
    let apps = [AppItem { slug: "steam".into(), name: "Steam".into(), ..Default::default() }];
    let ctx = RunContext { apps: &apps, ..Default::default() };

    for input in ["/стім", "/стим", "/steam"] {
        assert_eq!(run(input, &ctx), Ok(Action::LaunchApp { slug: "steam".into(), args: String::new() }), "{input}");
    }

    for input in ["/погода", "/weather", "/echo weather"] {
        assert_eq!(run(input, &ctx), Ok(Action::Weather { query: WeatherQuery::Forecast { city: None } }), "{input}");
    }

    for (a, b) in [("/weather", "/echo weather"), ("/calc 2+2", "/echo calc 2+2"), ("/погода Львів", "/weather Львів")]
    {
        assert_eq!(run(a, &ctx), run(b, &ctx), "{a} vs {b}");
    }
}

#[test]
fn execute_wt_and_app_and_ping() {
    let ctx = RunContext::default();
    assert_eq!(run("/wt", &ctx), Ok(Action::OpenTerminal));
    assert_eq!(run("/echo wt", &ctx), Ok(Action::OpenTerminal));
    assert_eq!(run("відкрий terminal", &ctx), Ok(Action::OpenTerminal));

    let apps = [AppItem { slug: "code".into(), name: "Visual Studio Code".into(), ..Default::default() }];
    let app_ctx = RunContext { apps: &apps, ..Default::default() };
    assert_eq!(run("/echo code", &app_ctx), Ok(Action::LaunchApp { slug: "code".into(), args: String::new() }));

    let cfg =
        CommandsConfig::parse(r#"{"commands":{"ping":{"cmd":"echo ping {target}","params":{"target":"string"}}}}"#)
            .unwrap();
    let ping_ctx = RunContext { config: Some(&cfg), ..Default::default() };
    let res = run("/echo ping 127.0.0.1", &ping_ctx).unwrap();
    match res {
        Action::Whitelisted(validated) => {
            assert_eq!(validated.name, "ping");
            assert!(matches!(validated.action, WhitelistAction::Exec { .. }));
        }
        other => panic!("expected whitelisted command, got {other:?}"),
    }
}

#[test]
fn execute_model_go_parity() {
    let ctx = RunContext::default();
    assert_eq!(run("/echo model", &ctx), Ok(Action::ShowModel));
    assert_eq!(run("/echo model gpt", &ctx), Ok(Action::SwitchModel { target: "gpt".into() }));
    assert_eq!(run("/model claude", &ctx), Ok(Action::SwitchModel { target: "claude".into() }));
}

#[test]
fn calc_word_operators_go_parity() {
    let ctx = RunContext::default();
    assert_eq!(
        run("/calc 24 плюс 8", &ctx),
        Ok(Action::Calc {
            expression: "24 + 8".into(),
            result: Some(CalcResult { expression: "24 + 8".into(), formatted: "32".into(), value: 32.0 }),
        })
    );
}

#[test]
fn currency_and_crypto_slash_go_parity() {
    let ctx = RunContext::default();

    for cmd in ["/currency", "/valuta", "/валюта", "/курс", "/currency rates"] {
        assert_eq!(run(cmd, &ctx), Ok(Action::Currency { query: CurrencyQuery::Rates }), "{cmd}");
    }
    assert_eq!(
        run("/currency 50 gbp", &ctx),
        Ok(Action::Currency { query: CurrencyQuery::Convert { amount: 50.0, from: "GBP".into(), to: None } })
    );
    assert_eq!(
        run("/currency 100 usd uah", &ctx),
        Ok(Action::Currency {
            query: CurrencyQuery::Convert { amount: 100.0, from: "USD".into(), to: Some("UAH".into()) },
        })
    );

    for cmd in ["/crypto", "/крипта", "/crypto rates"] {
        assert_eq!(run(cmd, &ctx), Ok(Action::Crypto { query: CryptoQuery::Rates }), "{cmd}");
    }
    assert_eq!(
        run("/eth", &ctx),
        Ok(Action::Crypto { query: CryptoQuery::Convert { amount: 1.0, from: "ETH".into(), to: None } })
    );
    assert_eq!(
        run("/crypto 0.5 eth uah", &ctx),
        Ok(Action::Crypto { query: CryptoQuery::Convert { amount: 0.5, from: "ETH".into(), to: Some("UAH".into()) } })
    );
    assert_eq!(
        run("/btc 0.5 usd", &ctx),
        Ok(Action::Crypto { query: CryptoQuery::Convert { amount: 0.5, from: "BTC".into(), to: Some("USD".into()) } })
    );
}

#[test]
fn recycle_bin_slash_go_parity() {
    let ctx = RunContext::default();
    for input in ["/bin", "/BIN", "/bin  "] {
        assert_eq!(run(input, &ctx), Ok(Action::OpenRecycleBin), "{input}");
    }
    assert!(matches!(run("/bin extra", &ctx), Err(SlashError::Usage(_))));

    let items = default_catalog();
    let bin_entries: Vec<_> = items.iter().filter(|i| i.name == "/bin").collect();
    assert_eq!(bin_entries.len(), 1);
    assert_eq!(bin_entries[0].category, Category::System);
    assert_eq!(bin_entries[0].description, "Open Recycle Bin");
    assert_eq!(bin_entries[0].example, "/bin");
    assert!(!bin_entries[0].requires_args);
    assert_eq!(canonical_builtin("bin"), Some("bin"));
}

#[test]
fn quota_slash_go_parity() {
    let ctx = RunContext::default();
    assert_eq!(run("/quota", &ctx), Ok(Action::ShowQuota { provider: QuotaProvider::All }));
    assert_eq!(run("/QUOTA claude", &ctx), Ok(Action::ShowQuota { provider: QuotaProvider::Claude }));
    assert_eq!(run("/quota chatgpt", &ctx), Ok(Action::ShowQuota { provider: QuotaProvider::ChatGpt }));
    assert!(matches!(run("/quota gemini", &ctx), Err(SlashError::Usage(_))));
    assert!(matches!(run("/quota invalid", &ctx), Err(SlashError::Usage(_))));
    assert!(default_catalog().iter().any(|c| c.name == "/quota"));
    assert_eq!(canonical_builtin("quota"), Some("quota"));
}

#[test]
fn windows_theme_slash_go_parity() {
    let ctx = RunContext::default();
    for (input, mode) in [
        ("/wintheme", WindowsThemeMode::Toggle),
        ("/wintheme toggle", WindowsThemeMode::Toggle),
        ("/wintheme dark", WindowsThemeMode::Dark),
        ("/wintheme Light", WindowsThemeMode::Light),
        ("/wintheme темна", WindowsThemeMode::Dark),
        ("/wintheme світла", WindowsThemeMode::Light),
        ("/темавіндовс", WindowsThemeMode::Toggle),
        ("/тема-віндовс темну", WindowsThemeMode::Dark),
    ] {
        assert_eq!(run(input, &ctx), Ok(Action::SetWindowsTheme { mode }), "{input}");
    }
    assert!(matches!(run("/wintheme sepia", &ctx), Err(SlashError::Usage(_))));

    for word in ["theme", "тема", "тему"] {
        assert_ne!(canonical_builtin(word), Some("wintheme"), "{word}");
    }
    let wintheme_entries: Vec<_> = default_catalog().into_iter().filter(|c| c.name.starts_with("/wintheme")).collect();
    assert_eq!(wintheme_entries.len(), 3);
    for item in wintheme_entries {
        assert_eq!(item.category, Category::System);
    }
}

#[test]
fn recorder_slash_go_parity() {
    let ctx = RunContext::default();
    for (input, expected_action, expected_arg) in [
        ("/record", RecordAction::Toggle, ""),
        ("/запис", RecordAction::Toggle, ""),
        ("/запис стоп", RecordAction::Stop, "стоп"),
        ("/record pause", RecordAction::Pause, "pause"),
        ("/запис мікрофон", RecordAction::MicOnly, "мікрофон"),
    ] {
        assert_eq!(
            run(input, &ctx),
            Ok(Action::Record { action: expected_action, arg: expected_arg.into() }),
            "{input}"
        );
    }
    let rec = default_catalog().into_iter().find(|c| c.name == "/record").unwrap();
    assert!(!rec.requires_args);
    assert_eq!(rec.category, Category::System);
}

#[test]
fn s11_2_all_remaining_commands_covered() {
    let projects =
        [ProjectItem { name: "echo_site".into(), path: r"D:\Projects\echo_site".into(), kind: "Rust".into() }];
    let workflows = [WorkflowItem { alias: "deploy".into(), name: "Deploy all".into() }];
    let apps = [AppItem { slug: "steam".into(), name: "Steam".into(), ..Default::default() }];
    let cfg = CommandsConfig::builtin();
    let ctx = RunContext { config: Some(&cfg), apps: &apps, projects: &projects, workflows: &workflows, clock: NOON };

    assert_eq!(run("", &ctx), Ok(Action::Empty));
    assert_eq!(run("/settings", &ctx), Ok(Action::OpenSettings));
    assert_eq!(run("/налаштування", &ctx), Ok(Action::OpenSettings));
    assert_eq!(
        run("/browser https://example.com", &ctx),
        Ok(Action::OpenBrowser { url: Some("https://example.com".into()) })
    );
    assert_eq!(run("/браузер", &ctx), Ok(Action::OpenBrowser { url: None }));
    assert_eq!(
        run("/weather set London", &ctx),
        Ok(Action::Weather { query: WeatherQuery::SetDefault { city: "London".into() } })
    );

    match run("/timer 15m Tea", &ctx).unwrap() {
        Action::StartTimer(t) => {
            assert_eq!(t.duration.as_secs(), 900);
            assert_eq!(t.label, "Tea");
            assert!(!t.is_remind);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(run("/timer bad", &ctx), Err(SlashError::InvalidArgs { .. })));

    match run("/remind tomorrow at 10:00 Meeting", &ctx).unwrap() {
        Action::StartTimer(t) => {
            assert!(t.is_remind);
            assert!(t.at_clock_time);
            assert_eq!(t.label, "Meeting");
        }
        other => panic!("{other:?}"),
    }

    assert_eq!(run("/stopwatch", &ctx), Ok(Action::Stopwatch { op: StopwatchOp::Start }));
    assert_eq!(run("/stopwatch lap", &ctx), Ok(Action::Stopwatch { op: StopwatchOp::Lap }));
    assert!(matches!(run("/stopwatch bogus", &ctx), Err(SlashError::Usage(_))));

    assert_eq!(run("/stats", &ctx), Ok(Action::ShowStats));
    for line in ["/speedtest", "/speed", "/спідтест"] {
        assert_eq!(run(line, &ctx), Ok(Action::SpeedTest { confirmed: false }), "{line}");
    }
    assert_eq!(run("/speedtest now", &ctx), Ok(Action::SpeedTest { confirmed: true }));
    assert!(matches!(run("/speedtest fast", &ctx), Err(SlashError::Usage(_))));
    assert_eq!(run("/find main.rs", &ctx), Ok(Action::FindFiles { query: "main.rs".into() }));
    assert_eq!(run("/file main.rs", &ctx), Ok(Action::FindFiles { query: "main.rs".into() }));

    assert_eq!(run("/project", &ctx), Ok(Action::ProjectLauncher));
    assert_eq!(
        run("/project echo_site", &ctx),
        Ok(Action::OpenProject { name: "echo_site".into(), path: r"D:\Projects\echo_site".into(), ide: None })
    );
    for ide in ["code", "cursor", "antigravity"] {
        assert_eq!(
            run(&format!("/{ide} echo_site"), &ctx),
            Ok(Action::OpenProject {
                name: "echo_site".into(),
                path: r"D:\Projects\echo_site".into(),
                ide: Some(ide.into()),
            })
        );
    }

    assert_eq!(run("/pass", &ctx), Ok(Action::GeneratePassword { length: 16 }));
    assert_eq!(run("/pass 32", &ctx), Ok(Action::GeneratePassword { length: 32 }));
    assert_eq!(run("/pass 999", &ctx), Ok(Action::GeneratePassword { length: 16 }));

    assert_eq!(run("/ip", &ctx), Ok(Action::IpCalc { query: "192.168.1.1/24".into() }));
    assert_eq!(run("/ip 10.0.0.1/8", &ctx), Ok(Action::IpCalc { query: "10.0.0.1/8".into() }));

    assert_eq!(run("/news", &ctx), Ok(Action::ShowNews { topic: "it".into() }));
    assert_eq!(run("/news ai", &ctx), Ok(Action::ShowNews { topic: "ai".into() }));

    assert_eq!(run("/screen", &ctx), Ok(Action::ScreenCapture { mode: ScreenMode::Screen }));
    assert_eq!(run("/ocr", &ctx), Ok(Action::ScreenCapture { mode: ScreenMode::Ocr }));

    assert_eq!(run("/map", &ctx), Ok(Action::Map { query: None }));
    assert_eq!(run("/map Kyiv", &ctx), Ok(Action::Map { query: Some("Kyiv".into()) }));
    assert_eq!(run("/мапа Львів", &ctx), Ok(Action::Map { query: Some("Львів".into()) }));
    for (line, shelf) in [("/clipboard", false), ("/буфер", false), ("/shelf", true), ("/полиця", true)] {
        assert_eq!(run(line, &ctx), Ok(Action::Clipboard { shelf }), "{line}");
    }
    assert_eq!(run("/sudoku", &ctx), Ok(Action::Sudoku));
    assert_eq!(run("/судоку", &ctx), Ok(Action::Sudoku));

    assert_eq!(run("/workflow", &ctx), Ok(Action::ListWorkflows));
    assert_eq!(run("/workflow deploy", &ctx), Ok(Action::RunWorkflow { target: "deploy".into() }));
    assert_eq!(run("/deploy", &ctx), Ok(Action::RunWorkflow { target: "deploy".into() }));
    assert_eq!(run("/run deploy", &ctx), Ok(Action::RunWorkflow { target: "deploy".into() }));

    assert_eq!(run("/ask explain Rust lifetimes", &ctx), Ok(Action::AskAi { prompt: "explain Rust lifetimes".into() }));
    assert_eq!(
        run("/start notepad foo.txt", &ctx),
        Ok(Action::LaunchTarget { target: "notepad".into(), args: "foo.txt".into() })
    );
    assert_eq!(run("/format c:", &ctx), Ok(Action::Unknown { input: "format c:".into() }));
    assert!(run("/ping 127.0.0.1; whoami", &ctx).is_err());
}

#[test]
fn suggestions_and_completion() {
    let cat = default_catalog();
    assert_eq!(suggest(&cat, "/").len(), cat.len());

    let we = suggest(&cat, "/we");
    assert_eq!(we[0].command.name, "/weather");

    let uk = suggest(&cat, "/пог");
    assert_eq!(uk[0].command.name, "/weather");
    assert_eq!(complete(&cat, "/пог").as_deref(), Some("/weather"));

    assert_eq!(complete(&cat, "/tim").as_deref(), Some("/timer "));
    assert_eq!(complete(&cat, "/wintheme l").as_deref(), Some("/wintheme light"));
    assert!(suggest(&cat, "/nonexistent_xyz").is_empty());
    assert_eq!(complete(&cat, "/nonexistent_xyz"), None);
}

#[test]
fn uk_catalog_has_all_slash_keys_and_valid_format() {
    let src = include_str!("../../i18n/uk.txt");
    let errors = crate::i18n::validate(src);
    assert!(errors.is_empty(), "uk.txt errors: {errors:?}");

    let mut keys = std::collections::HashSet::new();
    for line in src.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if let Some((k, _)) = line.split_once('\t') {
            keys.insert(k.replace("\\n", "\n").replace("\\t", "\t").replace("\\\\", "\\"));
        }
    }

    for item in default_catalog() {
        assert!(keys.contains(&item.description), "missing uk key for {:?}", item.description);
    }
    for required in [
        "/currency 100 USD EUR",
        "/timer 15m Tea",
        "/remind tomorrow at 10:00 Meeting",
        "Launch {name}",
        "Open {name} ({kind})",
        "Workflow: {name}",
        "Empty command. Type / to view the list.",
        "Usage: /quota [claude|chatgpt]",
        "Usage: /bin",
        "Usage: /wintheme [light|dark] (empty argument toggles)",
        "Usage: /stopwatch [start|pause|stop|reset|lap]",
    ] {
        assert!(keys.contains(required), "missing uk key {required:?}");
    }
}

fn catalogue(names: &[(&str, &str)]) -> Vec<AppItem> {
    names
        .iter()
        .map(|(name, exe)| AppItem {
            slug: crate::catalog::slugify(name),
            name: (*name).into(),
            exec_path: (*exe).into(),
            ..Default::default()
        })
        .collect()
}

#[test]
fn a_launch_verb_starts_the_app_it_names() {
    let apps = catalogue(&[
        ("Notepad++", r"C:\npp\notepad++.exe"),
        ("Notepad", r"C:\Windows\notepad.exe"),
        ("Visual Studio Code", r"C:\vs\Code.exe"),
        ("Word", r"C:\office\WINWORD.EXE"),
        ("Telegram Desktop", r"C:\tg\Telegram.exe"),
        ("Adobe Photoshop 2026", r"C:\ps\Photoshop.exe"),
    ]);
    let ctx = RunContext { config: Some(builtin_commands()), apps: &apps, ..Default::default() };
    let ran = |line: &str| match run(line, &ctx).unwrap() {
        Action::LaunchApp { slug, args } => (slug, args),
        other => panic!("{line}: {other:?}"),
    };
    for verb in crate::commands::slash::LAUNCH_VERBS {
        assert_eq!(ran(&format!("/{verb} notepad")), ("notepad".into(), String::new()), "{verb}");
        assert_eq!(ran(&format!("/{verb} Notepad foo.txt")), ("notepad".into(), "foo.txt".into()), "{verb}");
    }
    for (line, slug, args) in [
        ("/OPEN notepad++", "notepad++", ""),
        ("/open visual studio code", "visual-studio-code", ""),
        ("/open visual studio code \"C:\\my  dir\\a.rs\"", "visual-studio-code", "\"C:\\my  dir\\a.rs\""),
        ("/open code -n", "visual-studio-code", "-n"),
        ("/open notepad.exe", "notepad", ""),
        ("/відкрий блокнот", "notepad", ""),
        ("/запусти ворд звіт.docx", "word", "звіт.docx"),
        ("/open telegram", "telegram-desktop", ""),
        ("/open photoshop", "adobe-photoshop-2026", ""),
        // As before, without a verb.
        ("/notepad foo.txt", "notepad", "foo.txt"),
    ] {
        assert_eq!(ran(line), (slug.into(), args.into()), "{line}");
    }
}

#[test]
fn a_launch_verb_never_starts_an_unrelated_app() {
    let apps = catalogue(&[
        ("Open Office", r"C:\oo\soffice.exe"),
        ("Go", r"C:\go\go.exe"),
        ("Microsoft Edge", r"C:\edge\msedge.exe"),
        ("Visual Studio 2026", r"C:\vs\devenv.exe"),
        ("Windows Media Player", r"C:\wmp\wmplayer.exe"),
        ("VMware Tools", r"C:\vm\toolbox.exe"),
    ]);
    let ctx = RunContext { config: Some(builtin_commands()), apps: &apps, ..Default::default() };
    for line in [
        "/open notepad",
        "/go to notepad",
        "/open microsoft",
        "/open microsoft teams",
        "/open visual studio code",
        "/open player",
        "/open vmware",
        "/open nosuch.exe",
        "/відкрий щось незнайоме",
    ] {
        assert!(matches!(run(line, &ctx).unwrap(), Action::Unknown { .. }), "{line}: {:?}", run(line, &ctx));
    }
    let target = |line: &str| match run(line, &ctx).unwrap() {
        Action::LaunchTarget { target, args } => (target, args),
        other => panic!("{line}: {other:?}"),
    };
    assert_eq!(target("/start notepad foo.txt"), ("notepad".into(), "foo.txt".into()));
    assert_eq!(target("/chrome.exe"), ("chrome.exe".into(), String::new()));
}

#[test]
fn a_launch_verb_keeps_what_came_before_apps() {
    let apps = catalogue(&[("Notepad", "notepad.exe"), ("Services", r"C:\s\services-app.exe")]);
    let workflows = [WorkflowItem { alias: "notepad".into(), name: "Notes".into() }];
    let ctx = RunContext { config: Some(builtin_commands()), apps: &apps, workflows: &workflows, ..Default::default() };
    // `/run <alias>` was the alias before; other verbs never looked at aliases.
    assert_eq!(run("/run notepad", &ctx), Ok(Action::RunWorkflow { target: "notepad".into() }));
    assert_eq!(run("/open terminal", &ctx), Ok(Action::OpenTerminal));
    assert!(matches!(run("/open device manager", &ctx), Ok(Action::LaunchTarget { .. })));
    assert_eq!(run("/open services", &ctx), Ok(Action::LaunchApp { slug: "services".into(), args: String::new() }));
}

/// The parallel router decides as the runner does.
#[test]
fn both_routers_agree_on_launch_verbs() {
    use crate::commands::slash::{route, RouteContext, SlashRoute};
    let apps = catalogue(&[("Notepad", "notepad.exe"), ("Services", "s.exe"), ("Visual Studio", "devenv.exe")]);
    let cfg = builtin_commands();
    let ctx = RunContext { config: Some(cfg), apps: &apps, ..Default::default() };
    let is_app = |name: &str| named_app(&apps, name).is_some();
    let routes = RouteContext { config: Some(cfg), is_workflow: &|_| false, is_app: &is_app };
    for line in [
        "/open notepad",
        "/open notepad foo.txt",
        "/відкрий блокнот",
        "/go to visual studio a.sln",
        "/open visual studio code",
        "/open services",
        "/open device manager",
        "/open nosuch",
        "/open nosuch.exe",
        "/start nosuch foo.txt",
        "/start notepad foo.txt",
        "/regedit",
    ] {
        match (run(line, &ctx).unwrap(), route(line, &routes)) {
            (Action::LaunchApp { slug, args }, SlashRoute::App { name, args: other }) => {
                assert_eq!((slug.as_str(), args), (named_app(&apps, &name).unwrap().slug.as_str(), other), "{line}");
            }
            (Action::LaunchTarget { target, args }, SlashRoute::Launch { target: t, args: a }) => {
                assert_eq!((target, args), (t, a), "{line}");
            }
            (Action::Unknown { input }, SlashRoute::Unknown { input: other }) => assert_eq!(input, other, "{line}"),
            (a, b) => panic!("{line}: {a:?} and {b:?}"),
        }
    }
}

#[test]
fn typed_browser_domains_get_https() {
    for input in ["/browser github.com", "/браузер github.com:8443/path?q=rust"] {
        let target = input.split_once(' ').unwrap().1;
        assert_eq!(
            run(input, &RunContext::default()),
            Ok(Action::OpenBrowser { url: Some(format!("https://{target}")) }),
        );
    }
}
