use super::autocomplete::{match_commands, suggest};
use super::*;
use crate::catalog::{CatalogEntry, CatalogKind, Launch};
use crate::projects::UserAlias;
use crate::slash::{Category, SlashCommand};

fn command(name: &str, description: &str, category: Category) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        description: description.into(),
        example: name.into(),
        args_hint: None,
        category,
        aliases: Vec::new(),
        requires_args: false,
        score: 0,
        source: String::new(),
    }
}

/// The catalog of the 0.48 `EchoAutocomplete` tests.
fn commands() -> Vec<SlashCommand> {
    let mut list = vec![
        command("/weather", "Погода у місті", Category::Widget),
        command("/calc", "Калькулятор", Category::Widget),
        command("/work", "Воркфлоу: Робочий день", Category::Workflow),
        command("/steam", "Запустити Steam", Category::Terminal),
        command("/timer", "Таймер", Category::Widget),
        command("/settings", "Налаштування", Category::Widget),
    ];
    list[0].aliases = vec!["погода".into()];
    list[3].aliases = vec!["стім".into(), "стим".into()];
    list[4].requires_args = true;
    list
}

fn alias(slug: &str, name: &str) -> UserAlias {
    UserAlias { alias: slug.into(), name: name.into(), target: "D:\\work".into(), ..Default::default() }
}

fn names(draft: &str) -> Vec<String> {
    let list = commands();
    match_commands(draft, &list).into_iter().map(|i| list[i].name.clone()).collect()
}

struct World {
    commands: Vec<SlashCommand>,
    entries: Vec<CatalogEntry>,
    aliases: Vec<UserAlias>,
}

impl World {
    fn new() -> Self {
        let notepad = CatalogEntry {
            id: "notepad".into(),
            name: "Notepad".into(),
            kind: CatalogKind::Programs,
            launch: Launch::Exe { path: "C:\\notepad.exe".into() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        };
        Self { commands: commands(), entries: vec![notepad], aliases: vec![alias("work", "Work day")] }
    }
    fn sources(&self) -> Sources<'_> {
        Sources { commands: &self.commands, entries: &self.entries, aliases: &self.aliases, lang: "en" }
    }
    fn typed(&self, text: &str) -> PillInput {
        let mut input = PillInput::default();
        input.open();
        input.text.insert(text);
        input.refresh(&self.sources());
        input
    }
}

fn submit(query: &str, intent: Intent) -> Outcome {
    Outcome::Submit(Submit { query: query.into(), intent })
}

#[test]
fn every_spelling_of_a_query_finds_the_command() {
    for query in ["/wea", ">wea", "/echo wea", "/echo-wea", "/погода", "/WEA"] {
        assert_eq!(names(query), ["/weather"], "{query}");
    }
}

#[test]
fn bare_slash_lists_workflows_first_then_by_name() {
    assert_eq!(names("/")[..3], ["/work", "/calc", "/settings"]);
}

#[test]
fn tiers_beat_priority() {
    // "st" starts "steam"; "settings" only has the letters in its description, or not at all.
    assert_eq!(names("/st")[0], "/steam");
    // Name prefix: the workflow before the widgets.
    assert_eq!(names("/w"), ["/work", "/weather"]);
}

#[test]
fn keyword_phonetic_initials_and_selectors() {
    assert_eq!(names("/стім"), ["/steam"]);
    let mut list =
        vec![command("/vscode", "Launch", Category::Terminal), command("/office2", "Launch", Category::Terminal)];
    list[0].aliases = vec!["Visual Studio Code".into()];
    assert_eq!(match_commands("/vsc", &list), [0]);
    assert_eq!(match_commands("/studio", &list), [0]);
    // A version number must be present as a word.
    assert_eq!(match_commands("/vscode 3", &list), Vec::<usize>::new());
}

#[test]
fn plain_text_is_not_matched_against_commands() {
    assert!(names("weather").is_empty());
}

#[test]
fn arrows_wrap_and_tab_completes_without_sending() {
    let world = World::new();
    let mut input = world.typed("/");
    assert_eq!(input.list()[0].title, "/work");
    assert_eq!(input.key(NavKey::Down), Outcome::Handled);
    assert_eq!(input.list()[input.selected()].title, "/calc");
    assert_eq!(input.key(NavKey::Tab), Outcome::Edited);
    assert_eq!(input.text.text(), "/calc ");
    input.refresh(&world.sources());
    input.key(NavKey::Up);
    assert!(input.selected() < input.list().len().max(1));
}

#[test]
fn enter_sends_arguments_as_typed_and_clears_the_field() {
    let world = World::new();
    let mut input = world.typed("/calc 2+2");
    assert_eq!(input.key(NavKey::Enter), submit("/calc 2+2", Intent::Slash("/calc 2+2".into())));
    assert_eq!(input.text.text(), "");
    assert!(input.list().is_empty());
}

#[test]
fn enter_runs_the_highlighted_command_or_completes_one_with_arguments() {
    let world = World::new();
    let mut input = world.typed("/wea");
    assert_eq!(input.key(NavKey::Enter), submit("/weather", Intent::Slash("/weather".into())));
    let mut input = world.typed("/wor");
    assert_eq!(input.pick(0), submit("/work", Intent::Alias("work".into())));
    let mut input = world.typed("/tim");
    assert_eq!(input.key(NavKey::Enter), Outcome::Edited);
    assert_eq!(input.text.text(), "/timer ");
}

#[test]
fn escape_hides_the_list_then_closes_and_keeps_the_draft() {
    let world = World::new();
    let mut input = world.typed("/wea");
    assert_eq!(input.key(NavKey::Escape), Outcome::Handled);
    assert!(input.list().is_empty());
    assert!(input.is_open());
    assert_eq!(input.key(NavKey::Escape), Outcome::Close);
    assert!(!input.is_open());
    input.open();
    assert_eq!(input.text.text(), "/wea");
    assert_eq!(input.list().len(), 1);
}

#[test]
fn a_long_question_shows_no_list_and_is_asked() {
    let world = World::new();
    let text = "why is the sky blue at noon but red later";
    let mut input = world.typed(text);
    assert!(input.list().is_empty(), "{:?}", input.list());
    assert_eq!(input.key(NavKey::Enter), submit(text, Intent::Ask(text.into())));
}

#[test]
fn plain_text_offers_apps_and_keeps_the_typed_query() {
    let world = World::new();
    let mut input = world.typed("notepad");
    assert_eq!(input.list()[0].kind, ItemKind::App);
    assert!(input.list().len() <= super::autocomplete::MAX_PLAIN);
    assert_eq!(input.key(NavKey::Enter), submit("notepad", Intent::Target("C:\\notepad.exe".into())));
    assert!(suggest("   ", &world.sources()).is_empty());
}

#[test]
fn alias_drop_down_lists_aliases_and_toggles() {
    let world = World::new();
    let mut input = world.typed("");
    input.toggle_aliases(&world.sources());
    assert!(input.alias_menu());
    assert_eq!(input.list()[0].title, "/work");
    assert_eq!(input.key(NavKey::Enter), submit("/work", Intent::Alias("work".into())));
    input.toggle_aliases(&world.sources());
    input.toggle_aliases(&world.sources());
    assert!(input.list().is_empty());
}

#[test]
fn empty_enter_and_arrows_without_a_list_do_nothing() {
    let world = World::new();
    let mut input = world.typed("");
    assert_eq!(input.key(NavKey::Enter), Outcome::Ignored);
    assert_eq!(input.key(NavKey::Down), Outcome::Ignored);
    assert_eq!(input.key(NavKey::Tab), Outcome::Handled);
}

#[test]
fn slash_queries_match_names_not_descriptions() {
    let catalog = crate::slash::full_catalog(None, Default::default());
    let names: Vec<&str> = match_commands("/w", &catalog).into_iter().map(|i| catalog[i].name.as_str()).collect();
    assert!(names.contains(&"/weather") && names.contains(&"/wt"), "{names:?}");
    // "qwen" is only in its description.
    assert!(!names.contains(&"/model ollama"), "{names:?}");
    let typed: Vec<&str> = crate::slash::suggest(&catalog, "/w").iter().map(|s| s.command.name.as_str()).collect();
    assert!(typed.contains(&"/weather") && !typed.contains(&"/model ollama"), "{typed:?}");
}

fn entry(id: &str, name: &str, launch: Launch) -> CatalogEntry {
    CatalogEntry {
        id: id.into(),
        name: name.into(),
        kind: CatalogKind::Programs,
        launch,
        icon_source: None,
        keywords: vec![],
        aliases: vec![],
    }
}

/// The real catalog over installed apps, one project and one alias, as the bar builds it.
fn installed() -> World {
    let app = |id: &str, name: &str| entry(id, name, Launch::Exe { path: format!("C:\\apps\\{id}.exe") });
    let project = Launch::Project { path: "D:\\Projects\\echo_site".into(), project_type: String::new() };
    let entries = vec![
        app("steam", "Steam"),
        app("time", "Time"),
        app("calc", "Abacus"),
        app("screen-recorder-pro", "Screen Recorder Pro"),
        entry("echo_site", "echo_site", project),
    ];
    let aliases = vec![alias("work", "Work day")];
    let projects = crate::spotlight::projects(&entries);
    let workflows = [crate::slash::WorkflowItem { alias: "work".into(), name: "Work day".into() }];
    let commands = crate::slash::full_catalog(
        Some(crate::slash::builtin_commands()),
        crate::slash::CatalogExtras { projects: &projects, workflows: &workflows },
    );
    World { commands, entries, aliases }
}

/// What the pill and Spotlight (the chat shows Spotlight's rows) offer for `draft`.
fn offered(world: &World, draft: &str) -> [Vec<String>; 2] {
    let pill = suggest(draft, &world.sources()).into_iter().map(|i| i.title).collect();
    let rows = crate::spotlight::search(draft, &world.entries, &world.aliases, "en");
    [pill, rows.into_iter().map(|r| r.title).collect()]
}

#[test]
fn slash_offers_no_installed_apps_and_plain_text_does() {
    let world = installed();
    for draft in ["/", "/st", "/stea", "/scr", "/abac", ">", "/echo "] {
        for list in offered(&world, draft) {
            for app in ["/steam", "/time", "/screen-recorder-pro", "/screen recorder"] {
                assert!(!list.iter().any(|t| t == app), "{draft}: {list:?}");
            }
        }
    }
    // An app's name is no keyword of the command with the same slug.
    for list in offered(&world, "/abac") {
        assert!(!list.iter().any(|t| t == "/calc"), "{list:?}");
    }
    for list in offered(&world, "steam") {
        assert_eq!(list[0], "Steam");
    }
}

#[test]
fn bare_slash_is_aliases_then_commands_then_their_variants() {
    let world = installed();
    for list in offered(&world, "/") {
        assert_eq!(list[0], "/work");
        assert!(list.contains(&"/weather".to_string()), "{list:?}");
        let at = |name: &str| list.iter().position(|t| t == name).unwrap();
        assert!(at("/wt") < at("/model gpt"), "{list:?}");
    }
}

#[test]
fn projects_are_offered_only_after_their_command_and_a_space() {
    let world = installed();
    for draft in ["/", "/co", "/code", "/pro", "/echo_site"] {
        for list in offered(&world, draft) {
            assert!(!list.iter().any(|t| t.ends_with(" echo_site")), "{draft}: {list:?}");
        }
    }
    for head in ["code", "project", "cursor", "antigravity"] {
        for draft in [format!("/{head} "), format!("/{head} echo"), format!("/echo {head} ")] {
            for list in offered(&world, &draft) {
                assert!(list.contains(&format!("/{head} echo_site")), "{draft}: {list:?}");
            }
        }
    }
}

#[test]
fn enter_runs_an_app_typed_in_full_over_a_resembling_command() {
    let world = installed();
    // "/time" is the start of "/timer"; the registry's "/стім" is Steam.
    for typed in ["/steam", "/time", "/стім", "/Steam", "/screen-recorder-pro"] {
        // Nothing listed: Spotlight and the chat run what was typed.
        for list in offered(&world, typed) {
            assert!(list.is_empty(), "{typed}: {list:?}");
        }
        let mut input = world.typed(typed);
        assert_eq!(input.key(NavKey::Enter), submit(typed, Intent::Slash(typed.into())));
    }
    // A part of an app's name still completes to the command, and an exact command wins.
    let mut input = world.typed("/tim");
    assert_eq!(input.key(NavKey::Enter), Outcome::Edited);
    assert_eq!(input.text.text(), "/timer ");
    let mut input = world.typed("/calc");
    assert_eq!(input.key(NavKey::Enter), submit("/calc", Intent::Slash("/calc".into())));
    // Unknown words are sent as typed.
    let mut input = world.typed("/xyz");
    assert_eq!(input.key(NavKey::Enter), submit("/xyz", Intent::Slash("/xyz".into())));
}
