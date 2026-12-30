use echo_core::privacy::*;
use serde_json::{json, Value};

fn response(provider: &str, content: &str, finish: &str) -> LocalResponse {
    let envelope = if provider == "ollama" {
        json!({"message":{"content":content}, "done_reason":finish})
    } else {
        json!({"choices":[{"message":{"content":content}, "finish_reason":finish}]})
    };
    LocalResponse { status: 200, bytes: serde_json::to_vec(&envelope).unwrap() }
}
fn config(provider: &str) -> LocalConfig {
    let endpoint =
        Endpoint { url: "http://127.0.0.1:11435".into(), model: "local-test".into(), unavailable_reason: None };
    LocalConfig { provider: provider.into(), ollama: endpoint.clone(), lmstudio: endpoint.clone(), local: endpoint }
}

struct Harness<F> {
    infer: F,
    probes: Vec<String>,
    calls: Vec<(String, ModelRequest)>,
    yielded: bool,
    hung: bool,
    cancelled: bool,
}
fn harness<F>(infer: F) -> Harness<F>
where
    F: FnMut(&str, &ModelRequest) -> Result<LocalResponse, ModelError>,
{
    Harness { infer, probes: vec![], calls: vec![], yielded: false, hung: false, cancelled: false }
}
impl<F> LocalTransport for Harness<F>
where
    F: FnMut(&str, &ModelRequest) -> Result<LocalResponse, ModelError>,
{
    fn cancelled(&self) -> bool {
        self.cancelled
    }
    fn probe(&mut self, endpoint: &str, timeout_ms: u64) -> Result<(), ModelError> {
        assert_eq!(timeout_ms, 500);
        self.probes.push(endpoint.into());
        if self.hung {
            Err(ModelError::Unavailable("probe timeout".into()))
        } else {
            Ok(())
        }
    }
    fn yield_to_voice(&mut self) -> Result<(), ModelError> {
        self.yielded = true;
        Ok(())
    }
    fn infer(&mut self, provider: &str, request: &ModelRequest) -> Result<LocalResponse, ModelError> {
        assert!(!request.follow_redirects);
        assert_eq!(request.max_response_bytes, 2 << 20);
        assert_eq!(request.timeout_ms, 45_000);
        self.calls.push((provider.into(), request.clone()));
        (self.infer)(provider, request)
    }
}

#[test]
fn local_detector_protocols() {
    for provider in ["ollama", "lmstudio", "local"] {
        let mut transport = harness(|provider, request| {
            assert_eq!(request.body["model"], "local-test");
            assert_eq!(request.body["stream"], false);
            assert_eq!(request.body["messages"][0]["content"], MODEL_INSTRUCTION);
            assert_eq!(request.body["messages"][1]["content"], "Петренко");
            if provider == "ollama" {
                assert!(request.url.ends_with("/api/chat"));
                assert_eq!(request.body["format"], entity_schema());
                assert_eq!(request.body["options"]["num_predict"], 512);
            } else {
                assert!(request.url.ends_with("/v1/chat/completions"));
                assert_eq!(request.body["response_format"]["json_schema"]["schema"], entity_schema());
                assert_eq!(request.body["max_tokens"], 512);
            }
            Ok(response(provider, r#"{"entities":[{"text":"Петренко","type":"PERSON"}]}"#, "stop"))
        });
        let entities = detect_local(&config(provider), "Петренко", &mut transport).unwrap();
        assert_eq!(entities, [Entity::new("Петренко", "PERSON")]);
        assert_eq!(transport.yielded, provider == "local");
        assert!(transport.probes.is_empty());
    }
    for (provider, base, expected) in [
        ("ollama", "http://localhost:11434/api/", "http://localhost:11434/api/chat"),
        ("local", "http://[::1]:11435/v1/", "http://[::1]:11435/v1/chat/completions"),
    ] {
        assert_eq!(build_model_request(provider, base, "m", "t").unwrap().url, expected);
    }
}

#[test]
fn detector_schema_has_explicit_bounds() {
    let schema = entity_schema();
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["entities"]["maxItems"], 12);
    assert_eq!(schema["properties"]["entities"]["items"]["additionalProperties"], false);
    assert_eq!(schema["properties"]["entities"]["items"]["properties"]["text"]["maxLength"], 60);
    assert_eq!(
        schema["properties"]["entities"]["items"]["properties"]["type"]["enum"],
        json!(["PERSON", "ADDRESS", "ID", "PHONE", "OTHER"])
    );
    assert!(MODEL_INSTRUCTION.contains("кличному відмінку"));
    assert!(!MODEL_INSTRUCTION.contains("Олена"));
}

#[test]
fn local_detector_auto_fallback_and_invalid_json() {
    let mut transport = harness(|provider, _| {
        if provider == "ollama" {
            Ok(LocalResponse { status: 503, bytes: vec![] })
        } else {
            Ok(response(provider, r#"{"entities":[]}"#, "stop"))
        }
    });
    assert!(detect_local(&config("auto"), "text", &mut transport).unwrap().is_empty());
    assert_eq!(transport.calls.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["ollama", "lmstudio"]);
    assert_eq!(transport.probes.len(), 2);
    let mut transport = harness(|provider, _| Ok(response(provider, "not JSON", "stop")));
    let mut detect = |text: &str| detect_local(&config("ollama"), text, &mut transport);
    let result = Engine::default().prepare("a@example.com", &[], Some(&mut detect)).unwrap();
    assert!(!result.warning.is_empty());
    assert!(result.text.contains("[EMAIL_1]"));
}

#[test]
fn auto_skips_hung_http_server_via_bounded_probe() {
    let mut transport = harness(|provider, _| Ok(response(provider, r#"{"entities":[]}"#, "stop")));
    transport.hung = true;
    detect_local(&config("auto"), "Петро", &mut transport).unwrap();
    assert_eq!(transport.probes.len(), 2);
    assert_eq!(transport.calls.len(), 1);
    assert_eq!(transport.calls[0].0, "local");
    assert!(transport.yielded);
}

#[test]
fn detector_http_reasons_and_vocative() {
    for status in [401, 200] {
        let mut transport = harness(|_, request| {
            assert!(request.body["messages"][0]["content"].as_str().unwrap().contains("кличному відмінку"));
            Ok(LocalResponse { status, bytes: b"not JSON".to_vec() })
        });
        let error = detect_local(&config("local"), "Олено", &mut transport).unwrap_err();
        let wanted = if status == 401 { ModelError::Http(401) } else { ModelError::InvalidJson };
        assert_eq!(error.to_string(), wanted.to_string());
    }
}

#[test]
fn local_detector_rejects_remote_and_redirect() {
    for endpoint in [
        "https://example.com",
        "http://localhost.evil",
        "http://127.0.0.1.evil",
        "http://localhost@evil",
        "http://localhost:80@evil",
        "file://localhost/x",
        "http://localhost\\evil",
        "http://localhost%2eevil",
        "http://localhost:0",
        "http://localhost:70000",
        "http://[::1]evil",
        "http://localhost/?redirect=evil",
    ] {
        assert!(build_model_request("ollama", endpoint, "m", "private").is_err(), "{endpoint}");
        let mut cfg = config("ollama");
        cfg.ollama.url = endpoint.into();
        let mut transport = harness(|_, _| panic!("invalid endpoint reached transport"));
        assert!(detect_local(&cfg, "private", &mut transport).is_err());
        assert!(transport.calls.is_empty());
    }
    let mut transport = harness(|_, _| Ok(LocalResponse { status: 307, bytes: vec![] }));
    assert!(detect_local(&config("ollama"), "private", &mut transport).is_err());
    assert_eq!(transport.calls.len(), 1);
}

#[test]
fn local_detector_halves_truncated_chunk() {
    let text = format!("Олена прийшла. {}\nПетро пішов. {}", "слово ".repeat(150), "слово ".repeat(100));
    let mut transport = harness(|provider, request| {
        let text = request.body["messages"][1]["content"].as_str().unwrap();
        if text.chars().count() > 400 {
            return Ok(response(provider, r#"{"entities":[{"text":"Ол"#, "length"));
        }
        let entities: Vec<_> = ["Олена", "Петро"]
            .into_iter()
            .filter(|name| text.contains(name))
            .map(|name| Entity::new(name, "PERSON"))
            .collect();
        Ok(response(provider, &json!({"entities":entities}).to_string(), "stop"))
    });
    let entities = detect_local(&config("lmstudio"), &text, &mut transport).unwrap();
    for name in ["Олена", "Петро"] {
        assert!(entities.iter().any(|e| e.text == name));
    }
    assert!(transport.calls.len() >= 3);
    assert!(transport.calls.len() <= 31);
}

#[test]
fn repeated_and_invalid_model_output_fails_safe() {
    let mut bad = vec![
        "not JSON".to_string(),
        "{\"entities\":[".into(),
        "{}".into(),
        r#"{"entities":null}"#.into(),
        r#"{"entities":"Олена"}"#.into(),
        r#"{"entities":[],"ignored":true}"#.into(),
        r#"{"entities":[{"text":"Олена","type":"PERSON","ignored":true}]}"#.into(),
        r#"{"entities":[{"text":"Олена","type":"EMAIL"}]}"#.into(),
        r#"{"entities":[{"text":"","type":"PERSON"}]}"#.into(),
        r#"{"entities":[{"text":1,"type":"PERSON"}]}"#.into(),
        r#"{"entities":[],"entities":[]}"#.into(),
    ];
    bad.push(json!({"entities":[{"text":"ї".repeat(61),"type":"PERSON"}]}).to_string());
    bad.push(json!({"entities":vec![json!({"text":"Олена","type":"PERSON"}); 13]}).to_string());
    for output in bad {
        assert!(parse_entities(&output).is_err(), "accepted {output}");
        let mut transport = harness(|provider, _| Ok(response(provider, &output, "stop")));
        let mut detect = |text: &str| detect_local(&config("local"), text, &mut transport);
        let result =
            Engine::default().prepare("Олена: a@example.com +380 (67) 123-45-67", &[], Some(&mut detect)).unwrap();
        assert!(!result.warning.is_empty(), "{output}");
        assert!(result.text.contains("[EMAIL_1]"));
        assert!(result.text.contains("[ТЕЛЕФОН_1]"));
        assert_eq!(transport.calls.len(), 1);
    }
}

#[test]
fn repeated_grammar_loop_is_deduplicated_and_does_not_trigger_retry_tree() {
    let twice = r#"{"entities":[{"text":"Олена","type":"PERSON"},{"text":" оЛЕНА ","type":"PERSON"}]}"#;
    assert_eq!(parse_entities(twice).unwrap(), [Entity::new("Олена", "PERSON")]);
    let mut calls = 0;
    let mut detect = |_: &str| {
        calls += 1;
        Ok(vec![Entity::new("Олена", "PERSON"); 12])
    };
    let found = detect_adaptive(&"слово ".repeat(300), &mut detect).unwrap();
    assert_eq!(found, [Entity::new("Олена", "PERSON")]);
    assert_eq!(calls, 1);
}

#[test]
fn saturated_responses_split_or_warn_at_minimum_size() {
    let full: Vec<_> = (0..12).map(|i| Entity::new(&format!("Особа{i}"), "PERSON")).collect();
    let mut calls = 0;
    let mut detect = |text: &str| {
        calls += 1;
        if text.chars().count() >= 300 {
            Ok(full.clone())
        } else {
            Ok(vec![])
        }
    };
    assert!(detect_adaptive(&"я".repeat(600), &mut detect).unwrap().is_empty());
    assert_eq!(calls, 7);
    let mut detect = |_: &str| Ok(full.clone());
    assert_eq!(detect_adaptive("short", &mut detect), Err(ModelError::Full));
    let result = Engine::default().prepare("a@example.com", &[], Some(&mut detect)).unwrap();
    assert!(!result.warning.is_empty());
    assert_eq!(result.text, "[EMAIL_1]");
}

#[test]
fn response_bounds_and_finish_reason_are_enforced() {
    for provider in ["ollama", "local"] {
        let truncated = response(provider, "not JSON", "length");
        assert_eq!(parse_model_response(provider, 200, &truncated.bytes), Err(ModelError::Truncated));
        let missing = json!({"choices":[],"message":{}});
        assert!(parse_model_response(provider, 200, &serde_json::to_vec(&missing).unwrap()).is_err());
        assert_eq!(parse_model_response(provider, 307, b""), Err(ModelError::Http(307)));
        assert_eq!(
            parse_model_response(provider, 200, &vec![b' '; MAX_RESPONSE_BYTES + 1]),
            Err(ModelError::InvalidSchema)
        );
    }
    let entities = json!({"entities":[{"text":"ї".repeat(60), "type":"PERSON"}]}).to_string();
    assert_eq!(parse_entities(&entities).unwrap()[0].text.chars().count(), 60);
}

#[test]
fn provider_availability_reasons_and_cancellation() {
    let mut cfg = LocalConfig::default();
    cfg.local.unavailable_reason = Some("порт 11435 зайнятий іншою програмою".into());
    let mut transport = harness(|_, _| panic!("unavailable provider reached transport"));
    let error = detect_local(&cfg, "private", &mut transport).unwrap_err().to_string();
    for reason in ["Ollama is not running", "LM Studio is not running", "порт 11435 зайнятий іншою програмою"]
    {
        assert!(error.contains(reason));
    }
    transport.cancelled = true;
    assert_eq!(detect_local(&cfg, "private", &mut transport), Err(ModelError::Cancelled));
    assert!(build_model_request("openai", "http://localhost", "m", "private").is_err());
    let mut transport = harness(|_, _| Err(ModelError::Cancelled));
    assert_eq!(detect_local(&config("local"), "private", &mut transport), Err(ModelError::Cancelled));
}

#[test]
fn request_json_never_includes_replacement_map() {
    let mut engine = Engine::default();
    let result = engine.prepare("secret@example.com", &[], None).unwrap();
    let request = build_model_request("local", "http://localhost:11435", "m", &result.text).unwrap();
    let value: Value = serde_json::to_value(request).unwrap();
    let wire = value.to_string();
    assert!(!wire.contains("secret@example.com"));
    assert!(!wire.contains("map.json"));
    assert!(wire.contains("[EMAIL_1]"));
}
