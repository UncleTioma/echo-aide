use echo_core::resolve::*;
#[test]
fn parse_go_cases() {
    {
        let p = parse("Ехо, будь ласка, відкрий програму Microsoft Word.");
        assert_eq!(p.rest, "microsoft word", "address_politeness_verb_noun");
        assert_eq!(p.raw_rest, "Microsoft Word", "address_politeness_verb_noun");
        assert_eq!(p.verb, "open", "address_politeness_verb_noun");
        assert_eq!(p.engine, "", "address_politeness_verb_noun");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["microsoft", "word"]);
    }
    {
        let p = parse("Відкрій, будь ласка, Word!");
        assert_eq!(p.rest, "word", "whisper_first_word_with_politeness_after_verb");
        assert_eq!(p.raw_rest, "Word", "whisper_first_word_with_politeness_after_verb");
        assert_eq!(p.verb, "open", "whisper_first_word_with_politeness_after_verb");
        assert_eq!(p.engine, "", "whisper_first_word_with_politeness_after_verb");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["word"]);
    }
    {
        let p = parse("Що означає відкрій Word?");
        assert_eq!(p.rest, "що означає відкрій word", "question_keeps_non_leading_whisper_word");
        assert_eq!(p.raw_rest, "Що означає відкрій Word", "question_keeps_non_leading_whisper_word");
        assert_eq!(p.verb, "", "question_keeps_non_leading_whisper_word");
        assert_eq!(p.engine, "", "question_keeps_non_leading_whisper_word");
        assert!(!p.workflow_only);
        assert!(p.question);
        assert_eq!(p.words, ["що", "означає", "відкрій", "word"]);
    }
    {
        let p = parse("open application Microsoft Word, please");
        assert_eq!(p.rest, "microsoft word", "trailing_politeness");
        assert_eq!(p.raw_rest, "Microsoft Word", "trailing_politeness");
        assert_eq!(p.verb, "open", "trailing_politeness");
        assert_eq!(p.engine, "", "trailing_politeness");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["microsoft", "word"]);
    }
    {
        let p = parse("загугли рецепт борщу");
        assert_eq!(p.rest, "рецепт борщу", "search_google");
        assert_eq!(p.raw_rest, "рецепт борщу", "search_google");
        assert_eq!(p.verb, "search", "search_google");
        assert_eq!(p.engine, "google", "search_google");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["рецепт", "борщу"]);
    }
    {
        let p = parse("знайди в ютубі Lo-Fi");
        assert_eq!(p.rest, "lo-fi", "search_youtube");
        assert_eq!(p.raw_rest, "Lo-Fi", "search_youtube");
        assert_eq!(p.verb, "search", "search_youtube");
        assert_eq!(p.engine, "youtube", "search_youtube");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["lo", "fi"]);
    }
    {
        let p = parse("google");
        assert_eq!(p.rest, "google", "bare_google_not_search_verb");
        assert_eq!(p.raw_rest, "google", "bare_google_not_search_verb");
        assert_eq!(p.verb, "", "bare_google_not_search_verb");
        assert_eq!(p.engine, "", "bare_google_not_search_verb");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["google"]);
    }
    {
        let p = parse("google golang generics");
        assert_eq!(p.rest, "golang generics", "google_with_query_is_search");
        assert_eq!(p.raw_rest, "golang generics", "google_with_query_is_search");
        assert_eq!(p.verb, "search", "google_with_query_is_search");
        assert_eq!(p.engine, "google", "google_with_query_is_search");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["golang", "generics"]);
    }
    {
        let p = parse("запусти воркфлоу work");
        assert_eq!(p.rest, "work", "workflow_only");
        assert_eq!(p.raw_rest, "work", "workflow_only");
        assert_eq!(p.verb, "open", "workflow_only");
        assert_eq!(p.engine, "", "workflow_only");
        assert!(p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["work"]);
    }
    {
        let p = parse("f:main.go");
        assert_eq!(p.rest, "find main.go", "f_colon_prefix");
        assert_eq!(p.raw_rest, "find main.go", "f_colon_prefix");
        assert_eq!(p.verb, "", "f_colon_prefix");
        assert_eq!(p.engine, "", "f_colon_prefix");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["find", "main", "go"]);
    }
    {
        let p = parse("Запусти Mirror’s Edge");
        assert_eq!(p.rest, "mirror's edge", "apostrophe_normalization");
        assert_eq!(p.raw_rest, "Mirror's Edge", "apostrophe_normalization");
        assert_eq!(p.verb, "open", "apostrophe_normalization");
        assert_eq!(p.engine, "", "apostrophe_normalization");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["mirror", "s", "edge"]);
    }
    {
        let p = parse("Notepad++");
        assert_eq!(p.rest, "notepad++", "plus_kept_in_words");
        assert_eq!(p.raw_rest, "Notepad++", "plus_kept_in_words");
        assert_eq!(p.verb, "", "plus_kept_in_words");
        assert_eq!(p.engine, "", "plus_kept_in_words");
        assert!(!p.workflow_only);
        assert!(!p.question);
        assert_eq!(p.words, ["notepad++"]);
    }
}

fn cat(apps: &[(&str, &str, &[&str])], flows: &[(&str, &str)]) -> Catalog {
    let mut c = Catalog::default();
    c.apps = apps
        .iter()
        .map(|(slug, name, aliases)| CatalogApp {
            slug: (*slug).into(),
            name: (*name).into(),
            aliases: aliases.iter().map(|s| (*s).into()).collect(),
        })
        .collect();
    c.workflows =
        flows.iter().map(|(alias, name)| CatalogFlow { alias: (*alias).into(), name: (*name).into() }).collect();
    c.prepare();
    c
}
#[test]
fn resolve_empty_and_slash() {
    let c: Catalog = serde_json::from_str(include_str!("data/catalog.json")).unwrap();
    for q in ["", "   ", "/weather Київ", ">help"] {
        let res = resolve(q, Some(&c), &Options::default());
        assert!(res.items.is_empty());
        assert_eq!(res.best.kind, Kind::Empty);
        assert_eq!(res.query, q);
    }
}
#[test]
fn resolve_scores_and_rules() {
    let c = cat(
        &[
            ("steam", "Steam", &["стім"]),
            ("obs-studio", "OBS Studio", &[]),
            ("photoshop", "Adobe Photoshop", &[]),
            ("civ-v", "Sid Meier's Civilization V", &[]),
            ("civ-vii", "Sid Meier's Civilization VII", &[]),
        ],
        &[("work", "Робочий день"), ("steam", "Steam Work")],
    );
    let r = |q| resolve(q, Some(&c), &Options::default());
    let res = r("steam");
    assert_eq!((res.best.kind, res.best.id.as_str(), res.best.score), (Kind::Workflow, "steam", 100));
    let res = r("запусти воркфлоу work");
    assert_eq!((res.best.kind, res.best.id.as_str()), (Kind::Workflow, "work"));
    assert!(res.items.iter().all(|c| matches!(c.kind, Kind::Workflow | Kind::Ask)));
    for q in ["studio", "як мені встановити obs studio", "main.go", "що таке github.com"] {
        assert_eq!(r(q).best.kind, Kind::Ask, "{q}");
    }
    let res = r("загугли steam");
    assert_eq!((res.best.kind, res.best.id.as_str(), res.best.score), (Kind::Web, "google", 96));
    let res = r("сті");
    assert_eq!((res.best.kind, res.best.id.as_str(), res.best.score), (Kind::App, "steam", 90));
    assert_eq!(resolve("сті", Some(&c), &Options { voice: true, ..Options::default() }).best.kind, Kind::Ask);
    let res = r("wo");
    assert_eq!((res.best.kind, res.best.score), (Kind::Workflow, 84));
    assert_eq!(resolve("wo", Some(&c), &Options { voice: true, ..Options::default() }).best.kind, Kind::Ask);
}
#[test]
fn resolve_ties_and_pick() {
    let c = cat(
        &[
            ("civ-vii", "Sid Meier's Civilization VII", &[]),
            ("civ-v", "Sid Meier's Civilization V", &[]),
            ("word", "Word", &[]),
            ("vard", "Vard", &[]),
        ],
        &[],
    );
    let res = resolve("civilization", Some(&c), &Options::default());
    assert_eq!((res.best.kind, res.best.id.as_str(), res.best.score, res.best.strong), (Kind::App, "civ-v", 85, true));
    assert_eq!(res.best.action.slash, "/open_app civ-v");
    assert_eq!(
        (res.items[0].kind, res.items[0].id.as_str(), res.items[1].kind, res.items[1].id.as_str()),
        (Kind::App, "civ-v", Kind::App, "civ-vii")
    );
}
#[test]
fn resolve_phonetic_tie_and_exact_override() {
    let c = cat(
        &[("word", "Word", &[]), ("vard", "Vard", &[]), ("steam", "Steam", &[]), ("steam-vr", "Steam VR", &[])],
        &[],
    );
    let res = resolve("ворд", Some(&c), &Options::default());
    assert_eq!((res.best.kind, res.best.id.as_str(), res.best.score), (Kind::App, "vard", 82));
    assert_eq!((res.items[0].id.as_str(), res.items[1].id.as_str()), ("vard", "word"));
    let res = resolve("steam", Some(&c), &Options::default());
    assert_eq!((res.best.kind, res.best.id.as_str(), res.best.score), (Kind::App, "steam", 100));
}
#[test]
fn resolve_limit_preserves_ask_and_web() {
    let mut c = Catalog::default();
    c.apps = (0..10)
        .map(|i| CatalogApp { slug: format!("alpha-{i:02}"), name: format!("Alpha {i:02}"), ..CatalogApp::default() })
        .collect();
    c.prepare();
    let res = resolve("alpha", Some(&c), &Options { limit: 3, ..Options::default() });
    assert_eq!(res.items.len(), 5);
    for kind in [Kind::Ask, Kind::Web] {
        assert!(res.items.iter().any(|c| c.kind == kind));
    }
}
#[test]
fn resolve_localized_lang_options() {
    for (lang, title) in [("uk", "Погода"), ("en", "Weather")] {
        let res = resolve("weather in Kyiv", None, &Options { lang: lang.into(), ..Options::default() });
        assert_eq!((res.best.kind, res.best.title.as_str()), (Kind::Command, title));
    }
    let res = resolve("hello world", None, &Options { lang: "en".into(), ..Options::default() });
    assert_eq!((res.best.kind, res.best.title.as_str()), (Kind::Ask, "Ask Echo"));
}
