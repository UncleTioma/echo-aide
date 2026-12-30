use super::*;
use crate::{
    catalog::{CatalogEntry, CatalogKind, Launch as AppLaunch},
    resolve::{resolve, Catalog, CatalogApp, Kind, Options},
    spotlight::{search_with_tools, Intent, Row, TOOLS_GROUP},
};
use std::collections::HashSet;

fn all() -> Vec<usize> {
    (0..TABLE.len()).collect()
}

fn app(name: &str) -> CatalogEntry {
    CatalogEntry {
        id: crate::catalog::slugify(name),
        name: name.into(),
        kind: CatalogKind::Programs,
        launch: AppLaunch::Exe { path: format!(r"C:\Apps\{name}.exe") },
        icon_source: None,
        keywords: vec![],
        aliases: vec![],
    }
}

fn rows(query: &str, apps: &[&str]) -> Vec<Row> {
    let entries: Vec<_> = apps.iter().map(|n| app(n)).collect();
    search_with_tools(query, &entries, &[], &[], &all(), "en")
}

fn first(query: &str, apps: &[&str]) -> (String, &'static str) {
    let r = &rows(query, apps)[0];
    let what = match r.intent {
        Intent::Tool(id) => id.to_string(),
        _ => r.title.clone(),
    };
    (what, r.group)
}

/// Apps that must not get in the way of a tool asked for by name.
const APPS: &[&str] = &[
    "Google Chrome",
    "Visual Studio Code",
    "Terminal",
    "Notepad",
    "Paint",
    "SoundSwitch",
    "Revo Uninstaller",
    "Discord",
    "Component Services",
    "Services",
    "Registry Editor",
    "Control Panel",
    "Task Manager",
];

#[test]
fn ids_are_unique_and_both_names_are_there() {
    let mut ids = HashSet::new();
    for t in TABLE {
        assert!(ids.insert(t.id), "{}", t.id);
        assert!(!t.en.is_empty() && !t.uk.is_empty() && !t.cmd.is_empty(), "{}", t.id);
        assert!(t.synonyms.split('|').all(|s| !s.trim().is_empty()), "{}", t.id);
    }
    assert!((80..=125).contains(&TABLE.len()), "{}", TABLE.len());
}

#[test]
fn the_asked_queries_rank_first_in_both_languages() {
    let cases = [
        ("add or remove programs", "apps"),
        ("add remove", "apps"),
        ("uninstall", "apps"),
        ("видалити програму", "apps"),
        ("програми", "apps"),
        ("device manager", "devmgmt"),
        ("диспетчер пристроїв", "devmgmt"),
        ("диспетчер", "devmgmt"),
        ("appwiz.cpl", "appwiz"),
        ("appwiz", "appwiz"),
        ("devmgmt", "devmgmt"),
        ("devmgmt.msc", "devmgmt"),
        ("services", "services"),
        ("служби", "services"),
        ("environment variables", "env"),
        ("змінні середовища", "env"),
        ("реєстр", "regedit"),
        ("regedit", "regedit"),
        ("мережеві підключення", "ncpa"),
        ("ncpa", "ncpa"),
        ("панель керування", "control"),
        ("оновлення windows", "windows-update"),
        ("Device Mana", "devmgmt"),
        ("open device manager", "devmgmt"),
        ("відкрий диспетчер пристроїв", "devmgmt"),
        ("run dialog", "run"),
        ("devise manager", "devmgmt"),
    ];
    let mut wrong = Vec::new();
    for lang in ["en", "uk"] {
        let entries: Vec<_> = APPS.iter().map(|n| app(n)).collect();
        for (query, id) in cases {
            let top = search_with_tools(query, &entries, &[], &[], &all(), lang).remove(0);
            if top.intent != Intent::Tool(by_id(id).unwrap().id) {
                wrong.push(format!("{lang} {query}: {} ({:?})", top.title, top.intent));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_app_asked_for_by_name_wins() {
    for (query, apps, expected) in [
        ("sound", &["SoundSwitch"][..], "SoundSwitch"),
        ("sound", &["Sound"], "Sound"),
        ("code", &["Visual Studio Code"], "Visual Studio Code"),
        ("notepad", &["Notepad"], "Notepad"),
        ("chrome", &["Google Chrome"], "Google Chrome"),
        ("paint", &["Paint"], "Paint"),
        ("camera", &["Camera"], "Camera"),
        ("proxy", &["Proxy Switcher"], "Proxy Switcher"),
        ("command prompt", &["Command Prompt"], "Command Prompt"),
    ] {
        assert_eq!(first(query, apps), (expected.to_string(), "Apps"), "{query}");
    }
    // `terminal` is Echo's own command, above apps and tools alike.
    assert_eq!(first("terminal", &["Terminal"]).1, "Commands");
}

#[test]
fn a_word_that_only_sounds_close_brings_no_tool() {
    for (query, id) in [("update", "appdata"), ("paint", "protection"), ("paint", "mouse"), ("code", "signin")] {
        assert!(!rows(query, &[]).iter().any(|r| r.intent == Intent::Tool(by_id(id).unwrap().id)), "{query}: {id}");
    }
}

#[test]
fn a_tool_is_not_listed_twice() {
    for (query, name) in [("services", "Services"), ("registry editor", "Registry Editor"), ("cmd", "Command Prompt")] {
        let titles: Vec<_> = rows(query, APPS).into_iter().map(|r| r.title).filter(|t| t == name).collect();
        assert!(titles.len() <= 1, "{query}: {titles:?}");
    }
    let shells = rows("command prompt", &["Command Prompt"]);
    assert!(!shells.iter().any(|r| r.intent == Intent::Tool("cmd")));
}

#[test]
fn short_queries_get_few_tools_and_an_empty_one_none() {
    let tools = |q| rows(q, APPS).iter().filter(|r| r.group == TOOLS_GROUP).count();
    assert_eq!(tools(""), 0);
    assert_eq!(tools("s"), 0);
    assert!(tools("se") <= 3, "{}", tools("se"));
    assert!(tools("set") <= 6);
}

#[test]
fn rows_are_named_in_the_interface_language() {
    let row = |lang| search_with_tools("devmgmt", &[], &[], &[], &all(), lang).remove(0);
    assert_eq!((row("en").title.as_str(), row("en").detail.as_str()), ("Device Manager", "devmgmt.msc"));
    assert_eq!(row("uk").title, "Диспетчер пристроїв");
    assert_eq!(row("uk").group, TOOLS_GROUP);
}

#[test]
fn a_missing_tool_is_hidden() {
    let home = present(&|f| !f.ends_with("gpedit.msc") && !f.ends_with("secpol.msc"));
    for id in ["gpedit", "secpol", "lusrmgr", "bitlocker", "rsop"] {
        assert!(!home.iter().any(|&i| TABLE[i].id == id), "{id}");
    }
    assert!(home.iter().any(|&i| TABLE[i].id == "devmgmt"));
    let found = search_with_tools("gpedit.msc", &[], &[], &[], &home, "en");
    assert!(!found.iter().any(|r| r.intent == Intent::Tool("gpedit")));
    assert!(present(&|_| false).iter().all(|&i| matches!(TABLE[i].run, Run::Uri(_) | Run::Shell(_) | Run::Folder(_))));
}

#[test]
fn launches_carry_their_arguments_apart() {
    let l = by_id("appwiz").unwrap().launch(true);
    assert!(l.target.ends_with(r"\System32\control.exe") && l.args == "appwiz.cpl" && l.admin);
    let l = by_id("credentials").unwrap().launch(false);
    assert_eq!(l.args, "/name Microsoft.CredentialManager");
    let l = by_id("env").unwrap().launch(false);
    assert_eq!(l.args, "sysdm.cpl,EditEnvironmentVariables");
    let l = by_id("apps").unwrap().launch(true);
    assert_eq!((l.target.as_str(), l.args.as_str(), l.admin), ("ms-settings:appsfeatures", "", false));
    let l = by_id("temp").unwrap().launch(false);
    assert!(!l.target.contains('%'));
}

#[test]
fn voice_opens_only_an_exact_name_and_chat_questions_stay_questions() {
    let cat = Catalog::new(1, vec![CatalogApp::default()], vec![]).with_tools(&all());
    let best = |q: &str, voice| resolve(q, Some(&cat), &Options { voice, ..Default::default() }).best;
    assert_eq!(best("open device manager", true).action.slash, "/open_app wintool-devmgmt");
    assert!(best("open device", true).score < 80);
    assert_eq!(best("why is my device manager empty", false).kind, Kind::Ask);
    // The chat runs the best candidate unseen: half a name stays a question.
    let typed = |q: &str| resolve(q, Some(&cat), &Options { run: true, ..Default::default() }).best;
    assert_eq!(typed("count").kind, Kind::Ask);
    assert_eq!(typed("device manag").kind, Kind::Ask);
    assert_eq!(typed("device manager").kind, Kind::Tool);
}

/// Chat, pill and voice carry out the best candidate without showing it.
#[test]
fn run_unseen_a_bare_word_is_a_question_and_open_makes_it_a_request() {
    let cat = Catalog::new(1, vec![CatalogApp::default()], vec![]).with_tools(&all());
    let unseen = [
        ("chat", Options { run: true, ..Default::default() }),
        ("pill", Options { run: true, lang: "uk".into(), ..Default::default() }),
        ("voice", Options { run: true, voice: true, ..Default::default() }),
    ];
    let tool = |q: &str, opt: &Options| {
        let best = resolve(q, Some(&cat), opt).best;
        (best.kind == Kind::Tool).then_some(best.id)
    };
    let mut wrong = Vec::new();
    for (surface, opt) in &unseen {
        for q in [
            "theme",
            "sound",
            "logs",
            "camera",
            "resources",
            "update",
            "password",
            "run",
            "services",
            "fonts",
            "themes",
            "control",
            "colors",
            "privacy",
            "storage",
            "firewall",
            "registry",
            "programs",
            "uninstall",
            "тема",
            "звук",
            "логи",
            "камера",
            "ресурси",
            "служби",
            "шрифти",
            "теми",
            "кольори",
            "конфіденційність",
            "сховище",
            "реєстр",
            "програми",
            "оновлення",
        ] {
            if let Some(id) = tool(q, opt) {
                wrong.push(format!("{surface} {q}: {id}"));
            }
        }
        for (q, id) in [
            ("appwiz.cpl", "appwiz"),
            ("devmgmt.msc", "devmgmt"),
            ("devmgmt", "devmgmt"),
            ("regedit", "regedit"),
            ("msconfig", "msconfig"),
            ("services.msc", "services"),
            ("device manager", "devmgmt"),
            ("диспетчер пристроїв", "devmgmt"),
            ("open sound", "sound"),
            ("open services", "services"),
            ("open fonts", "fonts"),
            ("відкрий звук", "sound"),
            ("відкрий служби", "services"),
            ("запусти диспетчер пристроїв", "devmgmt"),
            ("open devmgmt.msc", "devmgmt"),
        ] {
            if tool(q, opt).as_deref() != Some(id) {
                wrong.push(format!("{surface} {q}: not {id}, {:?}", tool(q, opt)));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Spotlight shows the row, so a bare synonym still finds it.
    for q in ["sound", "звук", "служби", "update"] {
        assert!(tool(q, &Options::default()).is_some(), "{q}");
    }
}

/// The text given for `/open` and the model's "open app": only exact names and commands.
#[test]
fn a_tool_is_found_by_its_exact_name_or_command() {
    for q in ["regedit", "Device Manager", "диспетчер пристроїв", "devmgmt.msc", "wintool-devmgmt"] {
        assert!(find(q).is_some(), "{q}");
    }
    for q in ["device", "reg", "", "notepad"] {
        assert!(find(q).is_none(), "{q}");
    }
}

#[test]
fn slash_open_launches_a_tool_and_keeps_apps() {
    use crate::slash::{self, Action, RunContext};
    let apps = crate::spotlight::apps(&[app("Services")]);
    let ctx = RunContext { config: Some(slash::builtin_commands()), apps: &apps, ..Default::default() };
    let target = |line: &str| match slash::run(line, &ctx).unwrap() {
        Action::LaunchTarget { target, args } => (target, args),
        other => panic!("{line}: {other:?}"),
    };
    assert!(target("/open device manager").0.ends_with("devmgmt.msc"));
    assert!(target("/regedit").0.ends_with("regedit.exe"));
    assert_eq!(target("/open appwiz.cpl").1, "appwiz.cpl");
    assert!(matches!(slash::run("/open services", &ctx).unwrap(), Action::LaunchApp { .. }));
    // The resolver's own line reaches the tool through `open_app`.
    match slash::run("/open_app wintool-devmgmt", &ctx).unwrap() {
        Action::Whitelisted(v) => assert_eq!(v.preview, "open_app app=wintool-devmgmt"),
        other => panic!("{other:?}"),
    }
}

/// Not a budget test: prints what one search over the whole table costs.
#[test]
fn search_is_cheap() {
    let cat = Catalog::new(1, vec![], vec![]).with_tools(&all());
    let queries = ["a", "se", "device manager", "диспетчер", "add or remove programs", "zzzz"];
    let started = std::time::Instant::now();
    for i in 0..600 {
        std::hint::black_box(resolve(queries[i % queries.len()], Some(&cat), &Options::default()));
    }
    let each = started.elapsed() / 600;
    println!("search over {} tools: {each:?}", TABLE.len());
    assert!(each.as_millis() < 20, "{each:?}");
}
