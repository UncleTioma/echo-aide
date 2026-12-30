use super::answer_policy::{drop_looped_tail, is_simple_question, looks_looped, trim_loop};
use super::fallback::{format_fallback_reason, is_fallback_trigger, FallbackClient};
use super::local_auth::{local_warmup_payload, local_warmup_request, new_local_router_key, same_local_router_endpoint};
use super::prompts::format_prompt_date_utc;
use super::provider_client::ProviderClient;
use super::tests::MockLlm;
use super::tools::{
    build_tool_specs, command_reply_schema, extract_text_action, infer_tool_hints, parse_command_reply,
    select_commands_config, select_tools, validate_command_reply, CommandReply, CommandReplyError,
    ValidatedCommandReply,
};
use super::{BrainResponse, LlmClient};
use crate::http::CancelToken;
use crate::llama::LOCAL_MODEL_ID;
use crate::providers::openai::{OpenAiConfig, OpenAiProvider};
use crate::providers::{ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError, Response, ToolCall};
use crate::stream::{StreamEvent, Usage};
use echo_core::chat::{local_simple_history, ChatMessage};
use echo_core::commands::CommandsConfig;
use echo_core::i18n::Language;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

struct FakeProvider {
    id: String,
    response: Mutex<Result<Response, ProviderError>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl FakeProvider {
    fn new(id: &str, response: Result<Response, ProviderError>) -> Arc<Self> {
        Arc::new(Self { id: id.into(), response: Mutex::new(response), requests: Mutex::new(Vec::new()) })
    }
}

impl Provider for FakeProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn stream(&self, req: &ChatRequest, _cancel: CancelToken) -> Receiver<ChatEvent> {
        self.requests.lock().unwrap().push(req.clone());
        let (tx, rx) = channel();
        match self.response.lock().unwrap().clone() {
            Ok(resp) => {
                if !resp.text.is_empty() {
                    let _ = tx.send(StreamEvent::Delta(resp.text));
                }
                for (index, tc) in resp.tool_calls.into_iter().enumerate() {
                    let _ = tx.send(StreamEvent::ToolCall {
                        index,
                        id: (!tc.id.is_empty()).then_some(tc.id),
                        name: Some(tc.name),
                        arguments: tc.arguments.to_string(),
                    });
                }
                let _ = tx.send(StreamEvent::Done { usage: Some(Usage::default()) });
            }
            Err(err) => {
                let _ = tx.send(StreamEvent::Error(err.to_http()));
            }
        }
        rx
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(vec![ModelInfo::new("fake-model")])
    }
}

#[test]
fn answer_policy_is_simple_question() {
    let words = |n: usize| vec!["слово"; n].join(" ");
    let runes = |n: usize| "а".repeat(n);
    let r160 = runes(160);
    let r161 = runes(161);
    let w25 = words(25);
    let w26 = words(26);

    struct SimpleQuestionCase<'a>(&'a str, &'a str, Vec<ChatMessage>, bool, Vec<String>, bool);

    let cases = vec![
        SimpleQuestionCase(
            "simple short question with empty history",
            "Скільки днів у лютому?",
            vec![],
            false,
            vec![],
            true,
        ),
        SimpleQuestionCase("empty prompt", "   ", vec![], false, vec![], false),
        SimpleQuestionCase("attachment present", "Що тут?", vec![], true, vec![], false),
        SimpleQuestionCase(
            "document prompt",
            "[ІНСТРУКЦІЯ ДЛЯ АСИСТЕНТА: текст]\n=== Документ: file.txt ===",
            vec![],
            false,
            vec![],
            false,
        ),
        SimpleQuestionCase(
            "recording chat history by widget type",
            "Про що йшла мова?",
            vec![ChatMessage {
                role: "assistant".into(),
                kind: "recording".into(),
                widget_type: "recording".into(),
                ..Default::default()
            }],
            false,
            vec![],
            false,
        ),
        SimpleQuestionCase(
            "recording chat history by recording_task",
            "Уточни деталі",
            vec![ChatMessage {
                role: "assistant".into(),
                kind: "text".into(),
                widget_data: BTreeMap::from([("recording_task".into(), json!("summary"))]),
                ..Default::default()
            }],
            false,
            vec![],
            false,
        ),
        SimpleQuestionCase("hints present", "Яка погода?", vec![], false, vec!["weather".into()], false),
        SimpleQuestionCase("multiline prompt", "Перший рядок\nДругий рядок", vec![], false, vec![], false),
        SimpleQuestionCase("backtick present", "Поясни `fmt.Println`", vec![], false, vec![], false),
        SimpleQuestionCase("exactly 160 runes", &r160, vec![], false, vec![], true),
        SimpleQuestionCase("161 runes", &r161, vec![], false, vec![], false),
        SimpleQuestionCase("exactly 25 words", &w25, vec![], false, vec![], true),
        SimpleQuestionCase("26 words", &w26, vec![], false, vec![], false),
        SimpleQuestionCase(
            "previous assistant text from primary model",
            "А детальніше?",
            vec![
                ChatMessage { role: "user".into(), content: "Розкажи про Go".into(), ..Default::default() },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "text".into(),
                    content: "Go — це мова програмування.".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            false,
        ),
        SimpleQuestionCase(
            "standalone greeting after primary assistant text allows local",
            "Привіт, як справи?",
            vec![
                ChatMessage { role: "user".into(), content: "Розкажи про Go".into(), ..Default::default() },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "text".into(),
                    content: "Go — це мова програмування.".into(),
                    answered_by: "gemini".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            true,
        ),
        SimpleQuestionCase(
            "standalone factual question after primary assistant text allows local",
            "Хто написав Енеїду?",
            vec![
                ChatMessage { role: "user".into(), content: "Розкажи про Go".into(), ..Default::default() },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "text".into(),
                    content: "Go — це мова програмування.".into(),
                    answered_by: "gemini".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            true,
        ),
        SimpleQuestionCase(
            "previous assistant text from local model",
            "А у високосний рік?",
            vec![
                ChatMessage {
                    role: "user".into(), content: "Скільки днів у лютому?".into(), ..Default::default()
                },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "text".into(),
                    content: "28 днів.".into(),
                    answered_by: "local".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            true,
        ),
        SimpleQuestionCase(
            "widget message after local text still allows local",
            "Скільки днів у березні?",
            vec![
                ChatMessage {
                    role: "assistant".into(),
                    kind: "text".into(),
                    content: "28 днів.".into(),
                    answered_by: "local".into(),
                    ..Default::default()
                },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "widget".into(),
                    widget_type: "weather".into(),
                    content: "Погода".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            true,
        ),
        SimpleQuestionCase(
            "widget message after primary text still stays with primary",
            "Продовжи",
            vec![
                ChatMessage {
                    role: "assistant".into(),
                    kind: "text".into(),
                    content: "Відповідь".into(),
                    ..Default::default()
                },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "widget".into(),
                    widget_type: "timer".into(),
                    content: "Таймер".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            false,
        ),
        SimpleQuestionCase(
            "only widget assistant message in history allows local",
            "Яка столиця Польщі?",
            vec![
                ChatMessage { role: "user".into(), content: "таймер 5 хв".into(), ..Default::default() },
                ChatMessage {
                    role: "assistant".into(),
                    kind: "widget".into(),
                    widget_type: "timer".into(),
                    content: "Таймер".into(),
                    ..Default::default()
                },
            ],
            false,
            vec![],
            true,
        ),
    ];

    for SimpleQuestionCase(name, prompt, history, has_att, hints, want) in cases {
        assert_eq!(is_simple_question(prompt, &history, has_att, &hints), want, "{name}");
    }
}

#[test]
fn answer_policy_loop_detection_and_trim() {
    for (name, text, want) in [
        ("empty", "", false),
        ("normal multi-sentence", "У лютому зазвичай 28 днів. У високосний рік — 29 днів.", false),
        ("two identical sentences", "Так. Так.", false),
        ("non-consecutive repeats", "Так. Ні. Так. Так.", false),
        ("three identical sentences with periods", "Я не знаю. Я не знаю. Я не знаю.", true),
        ("three identical sentences across lines", "Відповідь:\nЦе тест.\nЦе тест.\nЦе тест", true),
        ("three identical with mixed case and decimals", "Число 3.14! число 3.14? Число 3.14.", true),
        ("numbered list is not looped", "Пункти:\n1. Перший.\n2. Другий.\n3. Третій.", false),
    ] {
        assert_eq!(looks_looped(text), want, "{name}");
    }

    let looped = format!(
        "DNS-записи можуть бути додані через DNS-сервери, або через {}DNS-сервери через",
        "DNS-сервери через ".repeat(12)
    );
    assert!(looks_looped(&looped));
    for ok in [
        "DNS перетворює доменні імена на IP-адреси. Це робить сервер, який зберігає записи, а клієнт звертається до нього через мережу.",
        "Ну ну ну, це ще не цикл.",
        "Так, так, так, так: чотири слова не цикл.",
    ] {
        assert!(!looks_looped(ok), "{ok}");
    }

    let trimmed = trim_loop(&looped);
    assert!(trimmed.starts_with("DNS-записи можуть бути додані через DNS-сервери"));
    assert!(!looks_looped(&trimmed));
    assert!(trimmed.ends_with('…'));
    assert_eq!(trim_loop("Звичайна відповідь без повторів."), "Звичайна відповідь без повторів.");

    let repeated = "слово ".repeat(10);
    let mut fc_resp = BrainResponse { text_response: repeated.clone(), has_function_call: true, ..Default::default() };
    drop_looped_tail(&mut fc_resp);
    assert_eq!(fc_resp.text_response, repeated);

    let mut txt_resp = BrainResponse { text_response: repeated.clone(), ..Default::default() };
    drop_looped_tail(&mut txt_resp);
    assert_ne!(txt_resp.text_response, repeated);
}

#[test]
fn fallback_client_behavior() {
    let cancel = CancelToken::new();

    {
        let primary = MockLlm::ok(BrainResponse { text_response: "Primary OK".into(), ..Default::default() });
        let fallback = MockLlm::ok(BrainResponse { text_response: "Fallback OK".into(), ..Default::default() });
        let fb = FallbackClient::new(Some(primary), Some(fallback), "Gemini", "Qwen 2.5 1.5B (Локальна)", None, None);
        let resp = fb.generate("test prompt", &[], Language::Uk, &cancel).unwrap();
        assert_eq!(resp.text_response, "Primary OK");
        assert_eq!(resp.fallback_notice, "");
        assert_eq!(resp.answered_by, "");
    }

    {
        let primary = MockLlm::err(ProviderError::RateLimited {
            retry_after: None,
            metric: None,
            hard: false,
            message: "429 rate limit exceeded".into(),
        });
        let fallback = MockLlm::ok(BrainResponse { text_response: "Fallback Answer".into(), ..Default::default() });
        let captured = Arc::new(Mutex::new((false, String::new(), String::new())));
        let captured_cb = captured.clone();
        let ensure_called = Arc::new(AtomicUsize::new(0));
        let ensure_cb = ensure_called.clone();

        let fb = FallbackClient::new(
            Some(primary),
            Some(fallback),
            "Gemini",
            "Qwen 2.5 1.5B (Локальна)",
            Some(Arc::new(move |_| {
                ensure_cb.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })),
            Some(Arc::new(move |reason, name| {
                *captured_cb.lock().unwrap() = (true, reason.to_string(), name.to_string());
            })),
        );
        let resp = fb.generate("test prompt", &[], Language::Uk, &cancel).unwrap();
        assert_eq!(resp.text_response, "Fallback Answer");
        assert_eq!(ensure_called.load(Ordering::SeqCst), 1);
        let (called, reason, name) = captured.lock().unwrap().clone();
        assert!(called && !reason.is_empty() && !name.is_empty());
        assert!(resp.fallback_notice.contains("Gemini") && resp.fallback_notice.contains("Qwen 2.5"));
        assert_eq!(resp.answered_by, "local");
    }

    {
        let fallback = MockLlm::ok(BrainResponse { text_response: "Fallback Only".into(), ..Default::default() });
        let fb = FallbackClient::new(None, Some(fallback), "OpenAI", "Qwen 2.5 1.5B (Локальна)", None, None);
        let resp = fb.generate("test prompt", &[], Language::Uk, &cancel).unwrap();
        assert_eq!(resp.text_response, "Fallback Only");
        assert!(resp.fallback_notice.contains("OpenAI") && resp.fallback_notice.contains("не налаштована"));
        assert_eq!(resp.answered_by, "local");
    }

    assert!(is_fallback_trigger(&ProviderError::Timeout));
    assert!(is_fallback_trigger(&ProviderError::Server { status: 503, message: "unavailable".into() }));
    assert!(!is_fallback_trigger(&ProviderError::BadRequest("bad model".into())));
    assert!(format_fallback_reason(&ProviderError::Timeout).contains("таймаут"));
}

#[test]
fn local_auth_and_warmup() {
    let key1 = new_local_router_key();
    let key2 = new_local_router_key();
    assert_eq!(key1.len(), 64);
    assert!(key1.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(key1, key2);

    assert!(same_local_router_endpoint("http://127.0.0.1:11435/v1", "http://127.0.0.1:11435"));
    assert!(same_local_router_endpoint("http://localhost:11435", "http://127.0.0.1:11435"));
    assert!(!same_local_router_endpoint("https://127.0.0.1:11435", "http://127.0.0.1:11435"));
    assert!(!same_local_router_endpoint("http://127.0.0.1:11436", "http://127.0.0.1:11435"));
    assert!(!same_local_router_endpoint("http://user@127.0.0.1:11435", "http://127.0.0.1:11435"));
    assert!(!same_local_router_endpoint("http://127.0.0.1:11435@evil.com", "http://127.0.0.1:11435"));
    assert!(!same_local_router_endpoint("http://example.com:11435", "http://127.0.0.1:11435"));

    let date_str = format_prompt_date_utc(1_798_243_200);
    assert_eq!(date_str, "2026-12-26, Saturday");
    let payload = local_warmup_payload("", &date_str, Language::En);
    assert_eq!(payload["model"], LOCAL_MODEL_ID);
    assert_eq!(payload["max_tokens"], 1);
    assert_eq!(payload["cache_prompt"], true);
    let msgs = payload["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["role"], "system");
    assert!(msgs[0]["content"].as_str().unwrap().contains("You are Echo"));
    assert_eq!(msgs[1]["role"], "user");
    assert_eq!(msgs[1]["content"], "привіт");

    let req = local_warmup_request(LOCAL_MODEL_ID, &date_str, Language::En);
    let key = Arc::new(Mutex::new("first-launch-fixture".to_string()));
    for expected in ["first-launch-fixture", "second-launch-fixture"] {
        *key.lock().unwrap() = expected.to_string();
        let current = key.lock().unwrap().clone();
        let provider = OpenAiProvider::new(OpenAiConfig::custom("local", "http://127.0.0.1:11435/v1", &current));
        let call = provider.build_call(&req).unwrap();
        let expected_auth = format!("Bearer {expected}");
        assert_eq!(call.header("Authorization"), Some(expected_auth.as_str()));
        assert_eq!(call.body["cache_prompt"], true);
    }

    let empty_provider = OpenAiProvider::new(OpenAiConfig::custom("local", "http://127.0.0.1:11435/v1", ""));
    assert_eq!(empty_provider.build_call(&req).unwrap().header("Authorization"), None);
}

#[test]
fn provider_client_calls_provider_trait_and_rotates_history() {
    let fake =
        FakeProvider::new("local", Ok(Response { text: "Ось результат".into(), tool_calls: vec![], usage: None }));
    let fake_dyn: Arc<dyn Provider> = fake.clone();
    let cfg = CommandsConfig::builtin();
    let client = ProviderClient::local_builtin(Arc::new(move || fake_dyn.clone()))
        .with_commands(cfg)
        .with_date_getter(Arc::new(|| "2026-12-26, Saturday".into()));

    let history = vec![
        ChatMessage { role: "user".into(), content: "а".repeat(2_000), ..Default::default() },
        ChatMessage {
            role: "assistant".into(),
            content: "б".repeat(2_000),
            answered_by: "local".into(),
            ..Default::default()
        },
    ];
    let local_hist = local_simple_history(&history);
    assert_eq!(local_hist.len(), 1);
    assert_eq!(local_hist[0].role, "assistant");

    let resp = client.generate_with_history(&local_hist, "Привіт", &[], Language::Uk, &CancelToken::new()).unwrap();
    assert_eq!(resp.text_response, "Ось результат");

    let reqs = fake.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].model, LOCAL_MODEL_ID);
    assert!(reqs[0].tools.is_empty());
    assert!(reqs[0].system.as_deref().unwrap().contains("Інструментів у тебе немає"));
    assert_eq!(reqs[0].extra["repeat_penalty"], 1.15);

    let fake_tool = FakeProvider::new(
        "gemini",
        Ok(Response {
            text: String::new(),
            tool_calls: vec![ToolCall { id: "c1".into(), name: "weather".into(), arguments: json!({"city": "Kyiv"}) }],
            usage: None,
        }),
    );
    let fake_tool_dyn: Arc<dyn Provider> = fake_tool.clone();
    let cloud = ProviderClient::new(fake_tool_dyn, "gemini-flash-lite-latest").with_commands(CommandsConfig::builtin());
    let tool_resp =
        cloud.generate("Яка погода у Києві?", &["weather".into()], Language::Uk, &CancelToken::new()).unwrap();
    assert!(tool_resp.has_function_call);
    assert_eq!(tool_resp.function_name, "weather");
    assert_eq!(tool_resp.arguments["city"], "Kyiv");
    let cloud_reqs = fake_tool.requests.lock().unwrap();
    assert_eq!(cloud_reqs[0].tools.len(), 1);
    assert_eq!(cloud_reqs[0].tools[0].name, "weather");
}

#[test]
fn tools_schema_and_structured_reply_validation_and_junk_fallback() {
    let cfg = CommandsConfig::parse(
        r#"{"commands":{
            "weather":{"description":"Weather command","params":{"city":"string","date?":"string"},"cmd":"internal_widget"},
            "timer":{"description":"Timer","params":{"duration":"string"},"cmd":"internal_widget"},
            "remind":{"description":"Remind","params":{"duration":"string"},"cmd":"internal_widget"},
            "ping_server":{"description":"Ping server","params":{"target":"string","count":"int"},"cmd":"ping -n {count} {target}"}
        }}"#,
    )
    .unwrap();

    let specs = build_tool_specs(&cfg, Language::En);
    assert_eq!(specs.len(), 4);
    let weather = specs.iter().find(|s| s.name == "weather").unwrap();
    assert_eq!(weather.json_schema["required"], json!(["city"]));

    assert!(select_tools(&specs, &[]).is_empty());
    assert!(select_tools(&specs, &["unknown".into()]).is_empty());
    assert_eq!(select_tools(&specs, &["timer".into()]).len(), 2);
    assert_eq!(select_commands_config(&cfg, &["weather".into()]).unwrap().commands.len(), 1);
    assert!(select_commands_config(&cfg, &[]).is_none());

    assert_eq!(infer_tool_hints("відкрий сайт монобанку"), vec!["browser"]);
    assert_eq!(infer_tool_hints("set a timer for 5 minutes"), vec!["timer"]);
    assert_eq!(infer_tool_hints("увімкни спотіфай"), vec!["open_app"]);

    assert_eq!(
        extract_text_action("open website monobank", "Opening website: https://monobank.ua."),
        Some(("browser".into(), json!({ "url": "https://monobank.ua" })))
    );
    assert_eq!(
        extract_text_action("запусти spotify", "Запускаю Spotify."),
        Some(("open_app".into(), json!({ "app": "Spotify" })))
    );

    let schema = command_reply_schema(Some(&cfg), &["timer".into()]);
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["command"]["enum"], json!(["remind", "timer"]));

    let fenced = "```json\n{\"kind\":\"command\",\"command\":\"ping_server\",\"arguments\":{\"target\":\"8.8.8.8\",\"count\":4}}\n```";
    assert!(matches!(parse_command_reply(fenced), Ok(CommandReply::Command { ref name, .. }) if name == "ping_server"));
    assert!(matches!(
        validate_command_reply(fenced, &cfg, Language::En),
        ValidatedCommandReply::Command(v) if v.name == "ping_server"
    ));

    let injection = r#"{"kind":"command","command":"ping_server","arguments":{"target":"8.8.8.8; whoami","count":4}}"#;
    assert_eq!(
        validate_command_reply(injection, &cfg, Language::En),
        ValidatedCommandReply::Text { text: "Could not process the model response.".into(), fallback_from_junk: true }
    );

    let unwhitelisted = r#"{"kind":"command","command":"rm_rf","arguments":{}}"#;
    assert_eq!(
        validate_command_reply(unwhitelisted, &cfg, Language::Uk),
        ValidatedCommandReply::Text {
            text: "Не вдалося обробити відповідь моделі.".into(), fallback_from_junk: true
        }
    );

    assert_eq!(parse_command_reply("  "), Err(CommandReplyError::Empty));
    assert_eq!(parse_command_reply("not json at all"), Err(CommandReplyError::InvalidJson));
    assert_eq!(
        validate_command_reply("{\"kind\":\"command\",\"command\":", &cfg, Language::En),
        ValidatedCommandReply::Text { text: "Could not process the model response.".into(), fallback_from_junk: true }
    );
    assert_eq!(
        validate_command_reply("Just a normal prose reply.", &cfg, Language::En),
        ValidatedCommandReply::Text { text: "Just a normal prose reply.".into(), fallback_from_junk: true }
    );
}
