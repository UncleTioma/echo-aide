//! Request JSON per provider (golden), tool schema translation, header and URL rules.

mod providers_common;

use std::sync::Arc;

use echo_brain::providers::anthropic::AnthropicProvider;
use echo_brain::providers::chatgpt::{ChatGptAuth, ChatGptProvider, MemoryTokenStore};
use echo_brain::providers::claude_code::ClaudeCodeProvider;
use echo_brain::providers::gemini::GeminiProvider;
use echo_brain::providers::ollama::OllamaProvider;
use echo_brain::providers::openai::{preset_for_url, OpenAiApi, OpenAiConfig, OpenAiProvider, PRESETS};
use echo_brain::providers::{ChatRequest, Message, Part, ProviderError, Role, ToolSpec};
use echo_brain::stream::Wire;
use providers_common::weather_tool;
use serde_json::{json, Value};

fn golden(s: &str) -> Value {
    serde_json::from_str(s).expect("golden is valid JSON")
}

/// System prompt, one tool, a finished tool round trip and a new question.
fn tool_round_trip() -> ChatRequest {
    ChatRequest {
        model: "m-1".into(),
        system: Some("Be brief.".into()),
        messages: vec![
            Message::user("Погода у Львові?"),
            Message {
                role: Role::Assistant,
                parts: vec![Part::ToolUse {
                    id: "call_1".into(),
                    name: "weather".into(),
                    arguments: json!({"city": "Львів"}),
                }],
            },
            Message {
                role: Role::User,
                parts: vec![Part::ToolResult {
                    id: "call_1".into(),
                    name: "weather".into(),
                    content: "{\"temp\":5}".into(),
                    is_error: false,
                }],
            },
        ],
        tools: vec![weather_tool()],
        temperature: Some(0.2),
        max_tokens: Some(400),
        ..Default::default()
    }
}

fn with_image() -> ChatRequest {
    ChatRequest {
        model: "m-1".into(),
        messages: vec![Message {
            role: Role::User,
            parts: vec![
                Part::Image { mime: "image/png".into(), data: "QUJD".into() },
                Part::Document { mime: "application/pdf".into(), name: "a.pdf".into(), data: "REVG".into() },
                Part::Text("що тут?".into()),
            ],
        }],
        ..Default::default()
    }
}

#[test]
fn tool_spec_from_params_matches_go_schema() {
    let t = ToolSpec::from_params(
        "forecast",
        "d",
        &[("date?", "string"), ("days", "int"), ("city", "text"), ("t", "float"), ("on", "bool")],
    );
    assert_eq!(
        t.json_schema,
        golden(
            r#"{"type":"object","required":["city","days","on","t"],"properties":{
              "city":{"type":"string","description":"city"},
              "date":{"type":"string","description":"Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"},
              "days":{"type":"integer","description":"days"},
              "on":{"type":"boolean","description":"on"},
              "t":{"type":"number","description":"t"}}}"#
        )
    );
}

#[test]
fn openai_chat_golden() {
    let p = OpenAiProvider::openai("sk-test");
    let call = p.build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "https://api.openai.com/v1/chat/completions");
    assert_eq!(call.header("authorization"), Some("Bearer sk-test"));
    assert_eq!(call.wire, Wire::OpenAiChat);
    assert_eq!(
        call.body,
        golden(
            r#"{
          "model":"m-1","stream":true,"stream_options":{"include_usage":true},
          "messages":[
            {"role":"system","content":"Be brief."},
            {"role":"user","content":"Погода у Львові?"},
            {"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"weather","arguments":"{\"city\":\"Львів\"}"}}]},
            {"role":"tool","tool_call_id":"call_1","content":"{\"temp\":5}"}],
          "tools":[{"type":"function","function":{"name":"weather","description":"Прогноз погоди","parameters":{
            "type":"object","required":["city"],"properties":{
              "city":{"type":"string","description":"city"},
              "date":{"type":"string","description":"Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"}}}}}],
          "temperature":0.2,"max_completion_tokens":400}"#
        )
    );
}

#[test]
fn openai_chat_images_and_files() {
    let call = OpenAiProvider::openai("k").build_call(&with_image()).unwrap();
    assert_eq!(
        call.body["messages"],
        golden(
            r#"[{"role":"user","content":[
              {"type":"image_url","image_url":{"url":"data:image/png;base64,QUJD"}},
              {"type":"file","file":{"filename":"a.pdf","file_data":"data:application/pdf;base64,REVG"}},
              {"type":"text","text":"що тут?"}]}]"#
        )
    );
}

#[test]
fn openai_compatible_server_uses_max_tokens_and_extra_fields() {
    let mut cfg = OpenAiConfig::custom("llama", "http://127.0.0.1:11435/v1/", "");
    cfg.stream_usage = false;
    let mut req = tool_round_trip();
    req.extra.insert("repeat_penalty".into(), json!(1.15));
    let call = OpenAiProvider::new(cfg).build_call(&req).unwrap();
    assert_eq!(call.url, "http://127.0.0.1:11435/v1/chat/completions");
    assert_eq!(call.header("authorization"), None, "no key, no header");
    assert_eq!(call.body["max_tokens"], 400);
    assert!(call.body.get("max_completion_tokens").is_none());
    assert!(call.body.get("stream_options").is_none());
    assert_eq!(call.body["repeat_penalty"], 1.15);
}

#[test]
fn openai_reasoning_models_get_no_temperature() {
    let mut req = tool_round_trip();
    req.model = "o3-mini".into();
    let call = OpenAiProvider::openai("k").build_call(&req).unwrap();
    assert!(call.body.get("temperature").is_none());
}

#[test]
fn presets_and_lm_studio() {
    assert_eq!(PRESETS[1].base_url, "https://api.deepseek.com/v1");
    assert_eq!(preset_for_url("https://API.DeepSeek.com/v1/").unwrap().id, "deepseek");
    assert_eq!(preset_for_url("https://api.openai.com/v1").unwrap().id, "openai");
    assert!(preset_for_url("http://localhost:1234/v1").is_none());
    let call = OpenAiProvider::deepseek("dk").build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "https://api.deepseek.com/v1/chat/completions");
    // Not the official API: max_tokens.
    assert_eq!(call.body["max_tokens"], 400);
    let lm = OpenAiProvider::lm_studio("").build_call(&tool_round_trip()).unwrap();
    assert_eq!(lm.url, "http://localhost:1234/v1/chat/completions");
    assert_eq!(lm.header("authorization"), None);
}

#[test]
fn openai_responses_golden() {
    let mut cfg = OpenAiConfig::from_preset(&PRESETS[0], "sk-test");
    cfg.api = OpenAiApi::Responses;
    let call = OpenAiProvider::new(cfg).build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "https://api.openai.com/v1/responses");
    assert_eq!(call.wire, Wire::OpenAiResponses);
    assert_eq!(
        call.body,
        golden(
            r#"{
          "model":"m-1","instructions":"Be brief.","store":false,"stream":true,
          "input":[
            {"role":"user","content":"Погода у Львові?"},
            {"type":"function_call","call_id":"call_1","name":"weather","arguments":"{\"city\":\"Львів\"}"},
            {"type":"function_call_output","call_id":"call_1","output":"{\"temp\":5}"}],
          "tools":[{"type":"function","name":"weather","description":"Прогноз погоди","parameters":{
            "type":"object","required":["city"],"properties":{
              "city":{"type":"string","description":"city"},
              "date":{"type":"string","description":"Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"}}}}],
          "temperature":0.2,"max_output_tokens":400}"#
        )
    );
}

#[test]
fn chatgpt_signin_body_has_namespace_and_no_sampling() {
    let auth = Arc::new(ChatGptAuth::new(Arc::new(MemoryTokenStore::default())));
    let call = ChatGptProvider::new(auth.clone()).build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "https://api.openai.com/v1/responses");
    assert!(call.header("authorization").is_none(), "token is added on the worker");
    let b = &call.body;
    assert!(b.get("temperature").is_none() && b.get("max_output_tokens").is_none());
    assert_eq!(b["store"], false);
    assert_eq!(b["tools"][0]["type"], "namespace");
    assert_eq!(b["tools"][0]["name"], "echo");
    assert_eq!(b["tools"][0]["tools"][0]["name"], "weather");
    let files = ChatGptProvider::new(auth).build_call(&with_image()).unwrap();
    assert_eq!(
        files.body["input"],
        golden(
            r#"[{"role":"user","content":[
              {"type":"input_image","image_url":"data:image/png;base64,QUJD"},
              {"type":"input_file","filename":"a.pdf","file_data":"data:application/pdf;base64,REVG"},
              {"type":"input_text","text":"що тут?"}]}]"#
        )
    );
}

#[test]
fn anthropic_golden() {
    let call = AnthropicProvider::new("ak-test").build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "https://api.anthropic.com/v1/messages");
    assert_eq!(call.header("x-api-key"), Some("ak-test"));
    assert_eq!(call.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(call.wire, Wire::Anthropic);
    assert_eq!(
        call.body,
        golden(
            r#"{
          "model":"m-1","max_tokens":400,"stream":true,"system":"Be brief.","temperature":0.2,
          "messages":[
            {"role":"user","content":"Погода у Львові?"},
            {"role":"assistant","content":[{"type":"tool_use","id":"call_1","name":"weather","input":{"city":"Львів"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1","content":"{\"temp\":5}"}]}],
          "tools":[{"name":"weather","description":"Прогноз погоди","input_schema":{
            "type":"object","required":["city"],"properties":{
              "city":{"type":"string","description":"city"},
              "date":{"type":"string","description":"Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"}}}}]}"#
        )
    );
}

#[test]
fn anthropic_media_defaults_and_errors() {
    let p = AnthropicProvider::new("ak");
    let call = p.build_call(&with_image()).unwrap();
    assert_eq!(call.body["max_tokens"], 4096, "mandatory field gets a default");
    assert_eq!(
        call.body["messages"][0]["content"],
        golden(
            r#"[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"QUJD"}},
                {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"REVG"}},
                {"type":"text","text":"що тут?"}]"#
        )
    );
    let mut failed = tool_round_trip();
    failed.messages[2].parts =
        vec![Part::ToolResult { id: "call_1".into(), name: "weather".into(), content: "boom".into(), is_error: true }];
    let b = p.build_call(&failed).unwrap().body;
    assert_eq!(b["messages"][2]["content"][0]["is_error"], true);
    assert!(matches!(AnthropicProvider::new("  ").build_call(&with_image()), Err(ProviderError::Auth(_))));
}

#[test]
fn gemini_golden_key_in_header_not_url() {
    let call = GeminiProvider::new("AIza-secret").build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "https://generativelanguage.googleapis.com/v1beta/models/m-1:streamGenerateContent?alt=sse");
    assert!(!call.url.contains("AIza-secret") && !call.url.contains("key="));
    assert_eq!(call.header("x-goog-api-key"), Some("AIza-secret"));
    assert_eq!(call.wire, Wire::Gemini);
    assert_eq!(
        call.body,
        golden(
            r#"{
          "systemInstruction":{"parts":[{"text":"Be brief."}]},
          "contents":[
            {"role":"user","parts":[{"text":"Погода у Львові?"}]},
            {"role":"model","parts":[{"functionCall":{"name":"weather","args":{"city":"Львів"}}}]},
            {"role":"user","parts":[{"functionResponse":{"name":"weather","response":{"temp":5}}}]}],
          "tools":[{"functionDeclarations":[{"name":"weather","description":"Прогноз погоди","parameters":{
            "type":"object","required":["city"],"properties":{
              "city":{"type":"string","description":"city"},
              "date":{"type":"string","description":"Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"}}}}]}],
          "generationConfig":{"temperature":0.2,"maxOutputTokens":400}}"#
        )
    );
}

#[test]
fn gemini_details() {
    let p = GeminiProvider::new("k");
    // Default model, `models/` prefix dropped, path-unsafe ids refused.
    let mut req = with_image();
    req.model = String::new();
    assert!(p.build_call(&req).unwrap().url.contains("/models/gemini-flash-lite-latest:"));
    req.model = "models/gemini-2.5-flash".into();
    assert!(p.build_call(&req).unwrap().url.contains("/models/gemini-2.5-flash:"));
    req.model = "../x?key=1".into();
    assert!(matches!(p.build_call(&req), Err(ProviderError::BadRequest(_))));
    // Media as inlineData.
    req.model = "g".into();
    assert_eq!(
        p.build_call(&req).unwrap().body["contents"][0]["parts"][0],
        json!({"inlineData": {"mimeType": "image/png", "data": "QUJD"}})
    );
    // A plain-text tool result is wrapped; an error result says so.
    let mut tr = tool_round_trip();
    tr.messages[2].parts =
        vec![Part::ToolResult { id: "1".into(), name: "weather".into(), content: "sunny".into(), is_error: false }];
    assert_eq!(
        p.build_call(&tr).unwrap().body["contents"][2]["parts"][0]["functionResponse"]["response"],
        json!({"result": "sunny"})
    );
    tr.messages[2].parts =
        vec![Part::ToolResult { id: "1".into(), name: "weather".into(), content: "boom".into(), is_error: true }];
    assert_eq!(
        p.build_call(&tr).unwrap().body["contents"][2]["parts"][0]["functionResponse"]["response"],
        json!({"error": "boom"})
    );
    assert!(matches!(GeminiProvider::new("").build_call(&req), Err(ProviderError::Auth(_))));
}

#[test]
fn gemini_schema_is_sanitised() {
    let tools = vec![
        // No parameters at all: Gemini rejects an empty OBJECT, so none are sent.
        ToolSpec::from_params("now", "time", &[]),
        ToolSpec {
            name: "t".into(),
            description: "d".into(),
            json_schema: json!({"$schema":"x","type":"object","additionalProperties":false,"required":[],
                "properties":{"a":{"type":"object","additionalProperties":false,"properties":{"b":{"type":"string"}}}}}),
        },
    ];
    let mut req = with_image();
    req.tools = tools;
    let decls = GeminiProvider::new("k").build_call(&req).unwrap().body["tools"][0]["functionDeclarations"].clone();
    assert_eq!(decls[0], json!({"name": "now", "description": "time"}));
    assert_eq!(
        decls[1]["parameters"],
        json!({"type":"object","properties":{"a":{"type":"object","properties":{"b":{"type":"string"}}}}})
    );
}

#[test]
fn ollama_golden() {
    // The Go settings stored the endpoint with `/v1`.
    let p = OllamaProvider::new("http://localhost:11434/v1/");
    let call = p.build_call(&tool_round_trip()).unwrap();
    assert_eq!(call.url, "http://localhost:11434/api/chat");
    assert_eq!(
        call.body,
        golden(
            r#"{
          "model":"m-1","stream":true,"options":{"temperature":0.2,"num_predict":400},
          "messages":[
            {"role":"system","content":"Be brief."},
            {"role":"user","content":"Погода у Львові?"},
            {"role":"assistant","content":"","tool_calls":[{"function":{"name":"weather","arguments":{"city":"Львів"}}}]},
            {"role":"tool","tool_name":"weather","content":"{\"temp\":5}"}],
          "tools":[{"type":"function","function":{"name":"weather","description":"Прогноз погоди","parameters":{
            "type":"object","required":["city"],"properties":{
              "city":{"type":"string","description":"city"},
              "date":{"type":"string","description":"Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"}}}}}]}"#
        )
    );
    let img = p.build_call(&with_image()).unwrap();
    assert_eq!(img.body["messages"][0]["images"], json!(["QUJD"]));
    assert_eq!(OllamaProvider::new("").build_call(&with_image()).unwrap().url, "http://localhost:11434/api/chat");
}

#[test]
fn missing_model_is_a_bad_request_everywhere() {
    let mut req = with_image();
    req.model = " ".into();
    assert!(matches!(OpenAiProvider::openai("k").build_call(&req), Err(ProviderError::BadRequest(_))));
    assert!(matches!(AnthropicProvider::new("k").build_call(&req), Err(ProviderError::BadRequest(_))));
    assert!(matches!(OllamaProvider::new("").build_call(&req), Err(ProviderError::BadRequest(_))));
}

#[test]
fn claude_code_command_line() {
    let p = ClaudeCodeProvider::new();
    let req = ChatRequest {
        model: "sonnet".into(),
        system: Some("Be brief.".into()),
        messages: vec![Message::user("hi")],
        ..Default::default()
    };
    let args = p.build_args(&req).unwrap();
    assert_eq!(
        args,
        [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--no-session-persistence",
            "--tools",
            "",
            "--strict-mcp-config",
            "--model",
            "sonnet",
            "--system-prompt",
            "Be brief."
        ]
    );
    // The prompt never goes on the command line.
    assert!(!args.iter().any(|a| a == "hi"));
    assert_eq!(ClaudeCodeProvider::build_prompt(&req), "hi");
    let multi = ChatRequest {
        messages: vec![Message::user("a"), Message::assistant("b"), Message::user("c")],
        ..Default::default()
    };
    assert_eq!(ClaudeCodeProvider::build_prompt(&multi), "User: a\n\nAssistant: b\n\nUser: c\n\nAssistant:");
}

#[test]
fn claude_code_refuses_what_it_cannot_do() {
    let p = ClaudeCodeProvider::new();
    assert!(matches!(p.build_args(&tool_round_trip()), Err(ProviderError::BadRequest(_))));
    assert!(matches!(p.build_args(&with_image()), Err(ProviderError::BadRequest(_))));
    let mut bad = ChatRequest { model: "x && calc".into(), messages: vec![Message::user("hi")], ..Default::default() };
    assert!(matches!(p.build_args(&bad), Err(ProviderError::BadRequest(_))));
    bad.model = "claude-sonnet-4-5[1m]".into();
    assert!(p.build_args(&bad).is_ok());
}
