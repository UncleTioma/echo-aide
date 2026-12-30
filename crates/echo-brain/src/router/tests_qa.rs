use super::{
    BrainResponse, BrainRouter, CoreCommandDispatcher, CoreSlashExecutor, LlmClient, RouteKind, SlashExecutor,
};
use crate::http::CancelToken;
use crate::providers::ProviderError;
use echo_core::chat::ChatMessage;
use echo_core::commands::CommandsConfig;
use echo_core::i18n::Language;
use echo_core::resolve::{Catalog, CatalogApp, CatalogFlow};
use echo_core::slash::{AppItem, WorkflowItem};
use std::sync::{Arc, Mutex};

struct ChatMockLlm {
    text: String,
}

impl LlmClient for ChatMockLlm {
    fn generate(
        &self,
        _prompt: &str,
        _hints: &[String],
        _lang: Language,
        _cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        Ok(BrainResponse { text_response: self.text.clone(), ..Default::default() })
    }

    fn generate_with_history(
        &self,
        _history: &[ChatMessage],
        _prompt: &str,
        _hints: &[String],
        _lang: Language,
        _cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        Ok(BrainResponse { text_response: self.text.clone(), ..Default::default() })
    }

    fn generate_with_attachments(
        &self,
        _history: &[ChatMessage],
        _prompt: &str,
        _attachments: &[super::RawAttachment],
        _hints: &[String],
        _lang: Language,
        _cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        Ok(BrainResponse { text_response: self.text.clone(), ..Default::default() })
    }

    fn generate_title(&self, _prompt: &str, _lang: Language, _cancel: &CancelToken) -> Result<String, ProviderError> {
        Ok("Title".into())
    }
}

#[test]
fn router_phonetic_launch_and_conversation_fallback() {
    let cat = Catalog::new(
        1,
        vec![
            CatalogApp { slug: "photoshop".into(), name: "Adobe Photoshop".into(), aliases: vec![] },
            CatalogApp { slug: "excel".into(), name: "Microsoft Excel".into(), aliases: vec![] },
            CatalogApp { slug: "word".into(), name: "Microsoft Word".into(), aliases: vec![] },
            CatalogApp { slug: "zoom".into(), name: "Zoom".into(), aliases: vec![] },
            CatalogApp { slug: "slack".into(), name: "Slack".into(), aliases: vec![] },
            CatalogApp { slug: "epic-games-launcher".into(), name: "Epic Games Launcher".into(), aliases: vec![] },
            CatalogApp { slug: "obs-studio".into(), name: "OBS Studio".into(), aliases: vec![] },
            CatalogApp { slug: "obsidian".into(), name: "Obsidian".into(), aliases: vec![] },
            CatalogApp { slug: "telegram".into(), name: "Telegram Desktop".into(), aliases: vec![] },
        ],
        vec![],
    );

    let apps: Vec<AppItem> = cat
        .apps
        .iter()
        .map(|a| AppItem { slug: a.slug.clone(), name: a.name.clone(), ..Default::default() })
        .collect();
    let slash = Arc::new(CoreSlashExecutor {
        config: Some(CommandsConfig::builtin()),
        apps,
        ..Default::default()
    });
    let llm = Arc::new(ChatMockLlm { text: "chat".into() });
    let router = BrainRouter::new(Some(llm), None, None);
    router.set_catalog(Arc::new(move || Some(cat.clone())));
    router.set_slash_runner(slash);

    let cancel = CancelToken::new();
    for (query, want_slug) in [
        ("відкрий фотошоп", "photoshop"),
        ("відкрий ексель", "excel"),
        ("відкрий ворд", "word"),
        ("відкрий епік геймс", "epic-games-launcher"),
        ("запусти обс", "obs-studio"),
        ("відкрий телеграм", "telegram"),
    ] {
        let got = router.process_input(query, false, &cancel).unwrap();
        assert_eq!(got.kind, RouteKind::Action, "{query}");
        let action = got.action.unwrap();
        assert!(action.is_app_launch, "{query}: {action:?}");
        assert_eq!(
            action.validated.as_ref().and_then(|v| match &v.action {
                echo_core::commands::Action::Widget { args } => args.get("app").map(String::as_str),
                _ => None,
            }),
            Some(want_slug),
            "{query}"
        );
    }

    for query in ["привіт", "дякую", "тест"] {
        let got = router.process_input(query, false, &cancel).unwrap();
        assert_eq!(got.kind, RouteKind::Text, "{query}");
        assert!(got.action.is_none(), "{query}");
    }
}

#[test]
fn voice_app_command_spelling_qa_table() {
    struct RecordingSlash {
        inputs: Mutex<Vec<String>>,
        inner: CoreSlashExecutor,
    }
    impl super::SlashExecutor for RecordingSlash {
        fn execute(&self, input: &str, lang: Language) -> Result<super::ActionResult, super::RouterError> {
            self.inputs.lock().unwrap().push(input.to_string());
            self.inner.execute(input, lang)
        }
    }

    let cat = Catalog::new(
        1,
        vec![
            CatalogApp { slug: "word".into(), name: "Microsoft Word".into(), aliases: vec![] },
            CatalogApp { slug: "excel".into(), name: "Microsoft Excel".into(), aliases: vec![] },
        ],
        vec![],
    );

    for (prompt, voice, want) in [
        ("Відкрій Word.", true, "/open_app word"),
        ("Відкрій, ворд.", true, "/open_app word"),
        ("Відкрий Word.", true, "/open_app word"),
        ("Відкрій Word.", false, "/open_app word"),
        ("Пустий ворд.", true, ""),
        ("Що означає відкрій Word?", true, ""),
        ("Відкрій невідому програму.", true, ""),
    ] {
        let slash = Arc::new(RecordingSlash {
            inputs: Mutex::new(Vec::new()),
            inner: CoreSlashExecutor::default(),
        });
        let llm = Arc::new(ChatMockLlm { text: "chat".into() });
        let c = cat.clone();
        let router = BrainRouter::new(Some(llm), None, None);
        router.set_catalog(Arc::new(move || Some(c.clone())));
        router.set_slash_runner(slash.clone());

        let _ = router.process_input(prompt, voice, &CancelToken::new()).unwrap();
        let got = slash.inputs.lock().unwrap().join(",");
        assert_eq!(got, want, "prompt={prompt:?} voice={voice}");
    }
}

#[test]
fn alias_launch_from_spotlight_and_router_produce_identical_result() {
    let workflows = vec![WorkflowItem { alias: "city-map".into(), name: "City Map Alias".into() }];
    let slash = Arc::new(CoreSlashExecutor {
        config: Some(CommandsConfig::builtin()),
        workflows,
        ..Default::default()
    });
    let cat = Catalog::new(
        1,
        vec![],
        vec![CatalogFlow { alias: "city-map".into(), name: "City Map Alias".into() }],
    );

    let router = BrainRouter::new(None, None, None);
    router.set_catalog(Arc::new(move || Some(cat.clone())));
    router.set_slash_runner(slash.clone());

    let spotlight_res = slash.execute("/echo city-map", Language::En).unwrap();
    let router_res = router.process_input("запусти аліас city-map", false, &CancelToken::new()).unwrap();
    let router_action = router_res.action.unwrap();

    assert_eq!(spotlight_res.widget_type, "workflow");
    assert_eq!(router_action, spotlight_res);
    assert!(!spotlight_res.is_app_launch);
    assert!(!router_action.is_app_launch);
}

#[test]
fn command_alias_from_spotlight_slash_and_router_match() {
    let workflows = vec![WorkflowItem { alias: "command-parity".into(), name: "Command parity".into() }];
    let slash = Arc::new(CoreSlashExecutor {
        config: Some(CommandsConfig::builtin()),
        workflows,
        ..Default::default()
    });
    let cat = Catalog::new(
        1,
        vec![],
        vec![CatalogFlow { alias: "command-parity".into(), name: "Command parity".into() }],
    );

    let router = BrainRouter::new(None, None, None);
    router.set_catalog(Arc::new(move || Some(cat.clone())));
    router.set_slash_runner(slash.clone());

    let cancel = CancelToken::new();
    let spotlight = slash.execute("/echo command-parity", Language::En).unwrap();
    let chat_alias = router.process_input("запусти аліас command-parity", false, &cancel).unwrap().action.unwrap();
    let chat_slash = router.process_input("/echo command-parity", false, &cancel).unwrap().action.unwrap();

    assert!(!spotlight.is_app_launch);
    assert_eq!(chat_alias, spotlight);
    assert_eq!(chat_slash, spotlight);
}

#[test]
fn router_url_and_command_auto_hide_semantics() {
    let cfg = CommandsConfig::parse(
        r#"{"commands":{
            "browser":{"description":"Open browser","params":{"url?":"string"},"cmd":"internal_widget"},
            "console_ping":{"description":"Ping","params":{"target":"string"},"cmd":"ping -n 1 {target}"}
        }}"#,
    )
    .unwrap();
    let dispatcher = Arc::new(CoreCommandDispatcher::new(cfg.clone(), None));
    let slash = Arc::new(CoreSlashExecutor {
        config: Some(cfg),
        ..Default::default()
    });

    let router = BrainRouter::new(None, Some(dispatcher), None);
    router.set_slash_runner(slash);

    let url_res = router
        .process_input("/browser https://example.com", false, &CancelToken::new())
        .unwrap();
    assert!(url_res.action.as_ref().unwrap().is_app_launch);

    let cmd_res = router
        .process_input("/console_ping 127.0.0.1", false, &CancelToken::new())
        .unwrap();
    assert!(!cmd_res.action.as_ref().unwrap().is_app_launch);
}
