//! Each provider against a local mock server (or a stub `claude` script):
//! recorded response shapes, error mapping, model lists, cancellation.

mod providers_common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use echo_brain::http::{CancelToken, HttpError};
use echo_brain::providers::anthropic::AnthropicProvider;
use echo_brain::providers::chatgpt::{
    pick_default_model, plan_problem, ChatGptAuth, ChatGptProvider, MemoryTokenStore, PlanProblem, TokenRecord,
    TokenStore, REQUIRED_SCOPE,
};
use echo_brain::providers::claude_code::ClaudeCodeProvider;
use echo_brain::providers::gemini::GeminiProvider;
use echo_brain::providers::ollama::OllamaProvider;
use echo_brain::providers::openai::{OpenAiConfig, OpenAiProvider};
use echo_brain::providers::{ChatRequest, Message, Provider, ProviderError, Secret};
use echo_brain::stream::{StreamEvent, Usage};
use providers_common::*;
use serde_json::json;

const SSE: &str = "text/event-stream";
const JSON: &str = "application/json";

fn usage(i: u64, o: u64) -> Option<Usage> {
    Some(Usage { input_tokens: Some(i), output_tokens: Some(o) })
}

fn openai_at(url: &str, key: &str) -> OpenAiProvider {
    OpenAiProvider::new(OpenAiConfig::custom("test", &format!("{url}/v1"), key))
}

fn with_weather(model: &str) -> ChatRequest {
    ChatRequest { tools: vec![weather_tool()], ..hello_request(model) }
}

// ---- recorded answers ------------------------------------------------------

const OPENAI_CHAT: &str = concat!(
    "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Зараз \"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"гляну.\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_9\",\"type\":\"function\",\"function\":{\"name\":\"weather\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"city\\\":\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Львів\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: {\"id\":\"c\",\"choices\":[],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7}}\n\n",
    "data: [DONE]\n\n",
);

const ANTHROPIC: &str = concat!(
    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":20,\"output_tokens\":1}}}\n\n",
    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Зараз гляну.\"}}\n\n",
    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"weather\",\"input\":{}}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\":\\\"Львів\\\"}\"}}\n\n",
    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":15}}\n\n",
    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
);

const GEMINI: &str = concat!(
    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Зараз гляну.\"}],\"role\":\"model\"}}]}\r\n\r\n",
    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"weather\",\"args\":{\"city\":\"Львів\"}}}],\"role\":\"model\"},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":9,\"candidatesTokenCount\":4}}\r\n\r\n",
);

const OLLAMA: &str = concat!(
    "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\"Зараз \"},\"done\":false}\n",
    "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\"гляну.\"},\"done\":false}\n",
    "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"weather\",\"arguments\":{\"city\":\"Львів\"}}}]},\"done\":false}\n",
    "{\"model\":\"m\",\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done_reason\":\"stop\",\"done\":true,\"prompt_eval_count\":30,\"eval_count\":12}\n",
);

fn check_tool_answer(p: &dyn Provider, id: &str, used: Option<Usage>) {
    let r = p.complete(&with_weather("m"), CancelToken::new()).unwrap();
    assert_eq!(r.text, "Зараз гляну.");
    assert_eq!(r.tool_calls.len(), 1);
    assert_eq!(r.tool_calls[0].id, id);
    assert_eq!(r.tool_calls[0].name, "weather");
    assert_eq!(r.tool_calls[0].arguments, json!({"city": "Львів"}));
    assert_eq!(r.usage, used);
}

#[test]
fn openai_stream_with_tool_call() {
    let (url, seen) = serve_fixed(200, SSE, "", OPENAI_CHAT.into());
    check_tool_answer(&openai_at(&url, "sk-x"), "call_9", usage(11, 7));
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(req.request_line(), "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(req.header("authorization").as_deref(), Some("Bearer sk-x"));
    assert_eq!(req.json()["stream"], true);
}

#[test]
fn anthropic_stream_with_tool_call() {
    let (url, seen) = serve_fixed(200, SSE, "", ANTHROPIC.into());
    check_tool_answer(&AnthropicProvider::with_base(&format!("{url}/v1"), "ak"), "toolu_1", usage(20, 15));
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(req.request_line(), "POST /v1/messages HTTP/1.1");
    assert_eq!(req.header("x-api-key").as_deref(), Some("ak"));
}

#[test]
fn gemini_stream_with_function_call_and_key_header() {
    let (url, seen) = serve_fixed(200, SSE, "", GEMINI.into());
    check_tool_answer(&GeminiProvider::with_base(&format!("{url}/v1beta"), "AIza-k"), "", usage(9, 4));
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(req.request_line(), "POST /v1beta/models/m:streamGenerateContent?alt=sse HTTP/1.1");
    assert_eq!(req.header("x-goog-api-key").as_deref(), Some("AIza-k"));
}

#[test]
fn ollama_ndjson_stream_with_tool_call() {
    let url = serve(|mut c, _| respond_chunked(&mut c, "application/x-ndjson", OLLAMA));
    check_tool_answer(&OllamaProvider::new(&url), "", usage(30, 12));
}

#[test]
fn ollama_errors_and_cut_stream() {
    let (url, _) = serve_fixed(404, JSON, "", r#"{"error":"model 'm' not found"}"#.into());
    let e = OllamaProvider::new(&url).complete(&hello_request("m"), CancelToken::new()).unwrap_err();
    assert_eq!(e, ProviderError::BadRequest("model 'm' not found".into()));

    let (url, _) = serve_fixed(200, "application/x-ndjson", "", "{\"error\":\"out of memory\"}\n".into());
    let e = OllamaProvider::new(&url).complete(&hello_request("m"), CancelToken::new()).unwrap_err();
    assert_eq!(e, ProviderError::Protocol("out of memory".into()));

    let (url, _) =
        serve_fixed(200, "application/x-ndjson", "", "{\"message\":{\"content\":\"a\"},\"done\":false}\n".into());
    let ev = drain(&OllamaProvider::new(&url).stream(&hello_request("m"), CancelToken::new()));
    assert!(matches!(ev.last(), Some(StreamEvent::Error(HttpError::Protocol(_)))), "{ev:?}");
}

// ---- errors ----------------------------------------------------------------

/// Every HTTP provider must map the same statuses the same way.
#[test]
fn error_statuses_for_every_provider() {
    type Make = fn(&str) -> Box<dyn Provider>;
    let makers: [(&str, Make); 4] = [
        ("openai", |u| Box::new(openai_at(u, "k"))),
        ("anthropic", |u| Box::new(AnthropicProvider::with_base(u, "k"))),
        ("gemini", |u| Box::new(GeminiProvider::with_base(u, "k"))),
        ("ollama", |u| Box::new(OllamaProvider::new(u))),
    ];
    let cases: [(u16, &str, &str); 5] = [
        (401, "", r#"{"error":{"message":"m"}}"#),
        (403, "", r#"{"error":{"message":"m"}}"#),
        (429, "Retry-After: 12\r\n", r#"{"error":{"message":"m"}}"#),
        (400, "", r#"{"error":{"message":"m"}}"#),
        (503, "", r#"{"error":{"message":"m"}}"#),
    ];
    for (status, headers, body) in cases {
        let (url, _) = serve_fixed(status, JSON, headers, body.into());
        for (name, make) in makers {
            let e = make(&url).complete(&hello_request("m"), CancelToken::new()).unwrap_err();
            let ok = match status {
                401 | 403 => e == ProviderError::Auth("m".into()),
                429 => {
                    matches!(&e, ProviderError::RateLimited { retry_after: Some(d), hard: false, .. } if d.as_secs() == 12)
                }
                400 => e == ProviderError::BadRequest("m".into()),
                _ => e == ProviderError::Server { status: 503, message: "m".into() },
            };
            assert!(ok, "{name} {status}: {e:?}");
        }
    }
}

#[test]
fn gemini_quota_body_gives_delay_and_metric() {
    let body = r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","message":"Quota exceeded","details":[
        {"@type":"type.googleapis.com/google.rpc.QuotaFailure","violations":[{"quotaMetric":"gl.googleapis.com/free_tier_requests"}]},
        {"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"34s"}]}}"#;
    let (url, _) = serve_fixed(429, JSON, "", body.into());
    let e = GeminiProvider::with_base(&url, "k").complete(&hello_request("m"), CancelToken::new()).unwrap_err();
    assert_eq!(
        e,
        ProviderError::RateLimited {
            retry_after: Some(Duration::from_secs(34)),
            metric: Some("gl.googleapis.com/free_tier_requests".into()),
            hard: false,
            message: "Quota exceeded".into()
        }
    );
}

#[test]
fn missing_key_ends_the_stream_with_auth() {
    let ev = drain(&AnthropicProvider::new("").stream(&hello_request("m"), CancelToken::new()));
    assert_eq!(ev.len(), 1);
    assert!(matches!(&ev[0], StreamEvent::Error(e) if matches!(ProviderError::from_http(e), ProviderError::Auth(_))));
}

#[test]
fn unreachable_server_is_a_network_error() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let e = openai_at(&format!("http://127.0.0.1:{port}"), "k")
        .complete(&hello_request("m"), CancelToken::new())
        .unwrap_err();
    assert!(matches!(e, ProviderError::Network(_) | ProviderError::Timeout), "{e:?}");
}

// ---- cancellation ----------------------------------------------------------

#[test]
fn cancel_stops_every_http_provider() {
    let sse_silent = serve(|mut c, _| {
        sse_head(&mut c);
        thread::sleep(Duration::from_secs(10));
    });
    let providers: [Box<dyn Provider>; 4] = [
        Box::new(openai_at(&sse_silent, "k")),
        Box::new(AnthropicProvider::with_base(&sse_silent, "k")),
        Box::new(GeminiProvider::with_base(&sse_silent, "k")),
        Box::new(OllamaProvider::new(&sse_silent)),
    ];
    for p in providers {
        let cancel = CancelToken::new();
        let rx = p.stream(&hello_request("m"), cancel.clone());
        thread::sleep(Duration::from_millis(150));
        let t = Instant::now();
        cancel.cancel();
        let ev = drain(&rx);
        assert_eq!(ev.last(), Some(&StreamEvent::Error(HttpError::Cancelled)), "{}", p.id());
        assert!(t.elapsed() < Duration::from_secs(1), "{}", p.id());
    }
}

// ---- model lists -----------------------------------------------------------

#[test]
fn openai_models_custom_base_keeps_all_and_sorts() {
    let (url, seen) =
        serve_fixed(200, JSON, "", r#"{"data":[{"id":"zeta"},{"id":"text-embedding-3"},{"id":"alpha"}]}"#.into());
    let ids: Vec<String> = openai_at(&url, "k").list_models().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["alpha", "text-embedding-3", "zeta"]);
    assert_eq!(seen.lock().unwrap()[0].request_line(), "GET /v1/models HTTP/1.1");
}

#[test]
fn openai_official_filter() {
    let v = json!({"data":[{"id":"gpt-4o"},{"id":"gpt-4o-audio-preview"},{"id":"text-embedding-3-small"},{"id":"o3-mini"},{"id":"dall-e-3"},{"id":"chatgpt-4o-latest"}]});
    let ids: Vec<String> =
        echo_brain::providers::openai::parse_models(&v, true, false).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["chatgpt-4o-latest", "gpt-4o", "o3-mini"]);
    assert!(matches!(OpenAiProvider::openai("").list_models(), Err(ProviderError::Auth(_))));
}

#[test]
fn lm_studio_tries_other_urls_and_shapes() {
    let url = serve(|mut c, r| {
        if r.request_line().starts_with("GET /api/v0/models ") {
            respond(&mut c, 200, JSON, "", r#"[{"id":"qwen"},{"name":"llama"},{"id":"qwen"}]"#);
        } else {
            respond(&mut c, 404, JSON, "", "{}");
        }
    });
    let ids: Vec<String> =
        OpenAiProvider::lm_studio(&format!("{url}/v1")).list_models().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["qwen", "llama"]);

    let (url, _) =
        serve_fixed(200, JSON, "", r#"{"object":"list","data":[{"id":"a"}],"models":[{"model":"b"}]}"#.into());
    let ids: Vec<String> =
        OpenAiProvider::lm_studio(&format!("{url}/v1")).list_models().unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["a", "b"]);
}

#[test]
fn anthropic_models() {
    let (url, seen) = serve_fixed(
        200,
        JSON,
        "",
        r#"{"data":[{"type":"model","id":"claude-sonnet-4-5","display_name":"Claude Sonnet 4.5"}]}"#.into(),
    );
    let m = AnthropicProvider::with_base(&format!("{url}/v1"), "ak").list_models().unwrap();
    assert_eq!((m[0].id.as_str(), m[0].display_name.as_str()), ("claude-sonnet-4-5", "Claude Sonnet 4.5"));
    let req = seen.lock().unwrap()[0].clone();
    assert_eq!(req.request_line(), "GET /v1/models?limit=100 HTTP/1.1");
    assert_eq!(req.header("anthropic-version").as_deref(), Some("2023-06-01"));
}

#[test]
fn ollama_tags() {
    let (url, seen) =
        serve_fixed(200, JSON, "", r#"{"models":[{"name":"qwen2.5:7b","model":"qwen2.5:7b","size":1}]}"#.into());
    let m = OllamaProvider::new(&url).list_models().unwrap();
    assert_eq!(m[0].id, "qwen2.5:7b");
    assert_eq!(seen.lock().unwrap()[0].request_line(), "GET /api/tags HTTP/1.1");
}

/// Port of `TestGeminiModelService_PaginationFilterSortAndHeader`.
#[test]
fn gemini_models_pages_filter_sort() {
    let url = serve(|mut c, r| {
        assert_eq!(r.header("x-goog-api-key").as_deref(), Some("AIza-secret"));
        assert!(!r.request_line().contains("AIza"));
        let model = |id: &str, name: &str, method: &str, out: u64| {
            json!({"name": format!("models/{id}"), "displayName": name, "supportedGenerationMethods": [method],
                   "inputTokenLimit": 1048576, "outputTokenLimit": out})
        };
        let body = if r.request_line().contains("pageToken=page-2") {
            json!({"models": [model("gemini-2.5-flash", "Gemini 2.5 Flash", "generateContent", 65536),
                              model("gemini-2.0-flash", "Gemini 2.0 Flash", "generateContent", 8192),
                              model("gemini-2.5-flash-preview-tts", "TTS", "generateContent", 1)]})
        } else {
            json!({"models": [model("gemini-2.5-pro", "Gemini 2.5 Pro", "generateContent", 65536),
                              model("text-embedding-004", "Embedding", "embedContent", 0)],
                   "nextPageToken": "page-2"})
        };
        respond(&mut c, 200, JSON, "", &body.to_string());
    });
    let m = GeminiProvider::with_base(&url, "AIza-secret").list_models().unwrap();
    let ids: Vec<&str> = m.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gemini-2.0-flash", "gemini-2.5-flash", "gemini-2.5-pro"]);
    assert_eq!((m[0].input_token_limit, m[0].output_token_limit), (Some(1048576), Some(8192)));
}

#[test]
fn gemini_bad_key_on_model_list_is_auth_and_does_not_leak() {
    let (url, _) = serve_fixed(
        400,
        JSON,
        "",
        r#"{"error":{"code":400,"status":"INVALID_ARGUMENT","message":"API key not valid."}}"#.into(),
    );
    let e = GeminiProvider::with_base(&url, "AIza-secret").list_models().unwrap_err();
    assert!(matches!(e, ProviderError::Auth(_)), "{e:?}");
    assert!(!e.to_string().contains("AIza-secret"));
}

/// Port of `TestGeminiAvailableModelsKeepsOnlyAnsweringModels`, with the caching and the limits.
#[test]
fn gemini_offers_only_answering_models_and_probes_each_once() {
    let (probes, now, most) =
        (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (seen, running, peak) = (probes.clone(), now, most.clone());
    let url = serve(move |mut c, r| {
        let line = r.request_line();
        if line.starts_with("GET") {
            let names =
                ["good", "quota", "gone", "busy"].map(String::from).into_iter().chain((0..16).map(|i| i.to_string()));
            let model = |n: String| json!({"name": format!("models/gemini-{n}"), "supportedGenerationMethods": ["generateContent"]});
            let models: Vec<_> = names.map(model).collect();
            return respond(&mut c, 200, JSON, "", &json!({"models": models}).to_string());
        }
        seen.fetch_add(1, Ordering::SeqCst);
        peak.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(30));
        running.fetch_sub(1, Ordering::SeqCst);
        let status = match () {
            () if line.contains("gemini-quota:generateContent") => 429,
            () if line.contains("gemini-gone:generateContent") => 404,
            () if line.contains("gemini-busy:generateContent") => 503,
            () => 200,
        };
        respond(&mut c, status, JSON, "", "{}");
    });
    let ids = |refresh| -> Vec<String> {
        // The chat makes a new provider each time.
        let list = GeminiProvider::with_base(&url, "key").available_models(refresh).unwrap();
        list.into_iter().map(|m| m.id).collect()
    };
    let first = ids(false);
    assert_eq!(first.len(), 17);
    assert!(
        first.contains(&"gemini-good".to_string())
            && !first.iter().any(|m| m.contains("quota") || m.contains("gone") || m.contains("busy"))
    );
    assert_eq!(probes.load(Ordering::SeqCst), 20);
    assert!((2..=8).contains(&most.load(Ordering::SeqCst)), "{}", most.load(Ordering::SeqCst));
    assert_eq!(ids(false), first);
    assert_eq!(probes.load(Ordering::SeqCst), 20, "opening the menu again asks nothing");
    assert_eq!(ids(true), first);
    assert_eq!(probes.load(Ordering::SeqCst), 40, "only the user's refresh asks again");
}

#[test]
fn gemini_that_never_answers_is_an_error_asked_once_and_no_network_keeps_the_list() {
    let (probes, online) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (seen, up) = (probes.clone(), online.clone());
    let url = serve(move |mut c, r| {
        if r.request_line().starts_with("GET") {
            let body = r#"{"models":[{"name":"models/gemini-x","supportedGenerationMethods":["generateContent"]}]}"#;
            return respond(&mut c, 200, JSON, "", body);
        }
        seen.fetch_add(1, Ordering::SeqCst);
        match up.load(Ordering::SeqCst) {
            0 => respond(&mut c, 503, JSON, "", "{}"),
            1 => drop(c),
            _ => respond(&mut c, 200, JSON, "", "{}"),
        }
    });
    let ask = |refresh| GeminiProvider::with_base(&url, "key").available_models(refresh);
    for _ in 0..2 {
        assert!(matches!(ask(false), Err(ProviderError::Unavailable(_))));
    }
    assert_eq!(probes.load(Ordering::SeqCst), 1, "a refused probe is remembered for a while");
    // The connection drops: that says nothing about the model.
    online.store(1, Ordering::SeqCst);
    assert_eq!(ask(true).unwrap().len(), 1);
    online.store(2, Ordering::SeqCst);
    assert_eq!(ask(false).unwrap().len(), 1);
    online.store(1, Ordering::SeqCst);
    assert_eq!(ask(true).unwrap().len(), 1);
}

/// A mock with `gemini-00`.. models, each answering after `delay` seconds.
fn gemini_models(count: usize, delay: fn(usize) -> u64) -> (String, Arc<AtomicUsize>) {
    let probes = Arc::new(AtomicUsize::new(0));
    let seen = probes.clone();
    let url = serve(move |mut c, r| {
        let line = r.request_line();
        if line.starts_with("GET") {
            let model =
                |i| json!({"name": format!("models/gemini-{i:02}"), "supportedGenerationMethods": ["generateContent"]});
            let models: Vec<_> = (0..count).map(model).collect();
            return respond(&mut c, 200, JSON, "", &json!({"models": models}).to_string());
        }
        seen.fetch_add(1, Ordering::SeqCst);
        let id = line.split("gemini-").nth(1).and_then(|s| s[..2].parse().ok()).unwrap();
        thread::sleep(Duration::from_secs(delay(id)));
        respond(&mut c, 200, JSON, "", "{}");
    });
    (url, probes)
}

fn ids(list: Vec<echo_brain::providers::ModelInfo>) -> Vec<String> {
    list.into_iter().map(|m| m.id).collect()
}

/// Rounds of 8 silent models took 8 s each: 48 s for these. The first works, in 3 s; it and the
/// silent ones give way early, which says nothing about them.
#[test]
fn gemini_check_with_many_silent_models_ends_in_time_and_hides_none_it_cut_short() {
    let (url, probes) = gemini_models(48, |i| {
        if i == 0 {
            3
        } else if i < 42 {
            60
        } else {
            0
        }
    });
    let started = Instant::now();
    let list = ids(GeminiProvider::with_base(&url, "key").available_models(false).unwrap());
    let took = started.elapsed();
    assert!(took < Duration::from_secs(16), "{took:?}");
    assert_eq!(list, (42..48).chain(0..42).map(|i| format!("gemini-{i:02}")).collect::<Vec<_>>());
    assert_eq!(probes.load(Ordering::SeqCst), 48, "each once");
}

#[test]
fn gemini_reports_models_as_they_answer_and_a_second_menu_joins_the_check() {
    let (url, probes) = gemini_models(12, |i| if i == 3 { 60 } else { 0 });
    let started = Instant::now();
    let ask = |refresh, current: &str| {
        let mut partial = Vec::new();
        let provider = GeminiProvider::with_base(&url, "key");
        let list = provider.available_models_live(refresh, current, &mut |l| partial.push((started.elapsed(), ids(l))));
        (ids(list.unwrap()), partial)
    };
    let (first, second) = thread::scope(|s| {
        let first = s.spawn(|| ask(false, "gemini-03"));
        thread::sleep(Duration::from_secs(1));
        // Closed and opened again, or Refresh, while the first is on its way.
        let second = s.spawn(|| ask(true, ""));
        (first.join().unwrap(), second.join().unwrap())
    });
    let all: Vec<String> = (0..12).map(|i| format!("gemini-{i:02}")).collect();
    let good: Vec<String> = all.iter().filter(|m| *m != "gemini-03").cloned().collect();
    let (list, partial) = first;
    assert_eq!(list, good);
    // The one in use can be picked before it answers; the others came long before the silent one gave up.
    let (at, most) = partial.iter().find(|(_, l)| l.len() == 12).expect("all the answers while one is awaited");
    assert_eq!(*most, all);
    assert!(*at < Duration::from_secs(4), "{at:?}");
    assert!(partial.iter().all(|(_, l)| l.is_sorted()), "{partial:?}");
    assert_eq!(second.0, good);
    assert_eq!(second.1.first().map(|p| p.1.clone()), Some(good));
    assert_eq!(probes.load(Ordering::SeqCst), 12, "one check for both");
}

// ---- ChatGPT sign-in -------------------------------------------------------

fn record(access: &str, expires_at: i64) -> TokenRecord {
    TokenRecord {
        issuer: "https://auth.openai.com".into(),
        subject: "s".into(),
        email: "a@example.com".into(),
        client_id: "client-1".into(),
        id_token: "idt".into(),
        access_token: Secret::new(access),
        refresh_token: Secret::new("refresh+1"),
        token_type: "Bearer".into(),
        expires_at,
        scopes: vec!["openid".into(), REQUIRED_SCOPE.into()],
    }
}

fn clock() -> i64 {
    1_000_000
}

fn chatgpt(store: Arc<MemoryTokenStore>, url: &str) -> (Arc<ChatGptAuth>, ChatGptProvider) {
    let auth = Arc::new(ChatGptAuth::new(store).with_token_endpoint(&format!("{url}/token")).with_clock(clock));
    (auth.clone(), ChatGptProvider::with_base(auth, &format!("{url}/v1")))
}

// Go testdata/chatgpt_*.sse.
const CGPT_TEXT: &str = concat!(
    "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n",
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Привіт\"}\n\n",
    "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Привіт\"}]}]}}\n\n",
);
const CGPT_FN_PREFIX: &str = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_2\",\"output\":[{\"type\":\"function_call\",\"name\":\"echo.weather\",\"arguments\":\"{\\\"city\\\":\\\"Київ\\\",\\\"date\\\":\\\"today\\\"}\"}]}}\n\n";
const CGPT_FN_NAMESPACE: &str = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_3\",\"output\":[{\"type\":\"function_call\",\"namespace\":\"echo\",\"name\":\"weather\",\"arguments\":\"{\\\"city\\\":\\\"Львів\\\"}\"}]}}\n\n";
const CGPT_UNKNOWN: &str = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_4\",\"output\":[{\"type\":\"function_call\",\"name\":\"echo.delete_everything\",\"arguments\":\"{}\"}]}}\n\n";
const CGPT_LIMIT: &str = "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"id\":\"resp_5\",\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\",\"message\":\"Usage limit exceeded\"}}}\n\n";
const CGPT_INCOMPLETE: &str = concat!(
    "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_6\"}}\n\n",
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Початок\"}\n\n",
);

fn ask_chatgpt(body: &str) -> Result<echo_brain::providers::Response, ProviderError> {
    let (url, _) = serve_fixed(200, SSE, "", body.into());
    let store = Arc::new(MemoryTokenStore::with(record("tok", clock() + 3600)));
    chatgpt(store, &url).1.complete(&with_weather("gpt-5-mini"), CancelToken::new())
}

#[test]
fn chatgpt_recorded_answers() {
    let r = ask_chatgpt(CGPT_TEXT).unwrap();
    assert_eq!((r.text.as_str(), r.tool_calls.len()), ("Привіт", 0));

    for (body, city) in [(CGPT_FN_PREFIX, "Київ"), (CGPT_FN_NAMESPACE, "Львів")] {
        let r = ask_chatgpt(body).unwrap();
        assert_eq!(r.tool_calls[0].name, "weather");
        assert_eq!(r.tool_calls[0].arguments["city"], city);
    }

    let r = ask_chatgpt(CGPT_UNKNOWN).unwrap();
    assert!(r.tool_calls.is_empty());
    assert_eq!(r.text, "Модель запросила невідому команду");

    assert!(matches!(ask_chatgpt(CGPT_LIMIT), Err(ProviderError::RateLimited { hard: true, .. })));
    assert!(matches!(ask_chatgpt(CGPT_INCOMPLETE), Err(ProviderError::Protocol(_))));
}

#[test]
fn chatgpt_401_forces_one_refresh_and_retries() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls2 = calls.clone();
    let url = serve(move |mut c, r| {
        if r.request_line().starts_with("POST /token ") {
            assert_eq!(r.header("content-type").as_deref(), Some("application/x-www-form-urlencoded"));
            assert_eq!(
                r.body,
                "grant_type=refresh_token&client_id=client-1&refresh_token=refresh%2B1&resource=https%3A%2F%2Fapi.openai.com%2Fv1"
            );
            respond(
                &mut c,
                200,
                JSON,
                "",
                r#"{"access_token":"tok-2","refresh_token":"refresh-2","expires_in":600,"token_type":"Bearer"}"#,
            );
        } else if calls2.fetch_add(1, Ordering::SeqCst) == 0 {
            assert_eq!(r.header("authorization").as_deref(), Some("Bearer tok-1"));
            respond(
                &mut c,
                401,
                JSON,
                "",
                r#"{"error":{"code":"subscription_sharing_invalid_user","message":"expired"}}"#,
            );
        } else {
            assert_eq!(r.header("authorization").as_deref(), Some("Bearer tok-2"));
            respond(&mut c, 200, SSE, "", CGPT_TEXT);
        }
    });
    let store = Arc::new(MemoryTokenStore::with(record("tok-1", clock() + 3600)));
    let r = chatgpt(store.clone(), &url).1.complete(&hello_request("gpt-5-mini"), CancelToken::new()).unwrap();
    assert_eq!(r.text, "Привіт");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let saved = store.load().unwrap().unwrap();
    assert_eq!(saved.access_token.expose(), "tok-2");
    assert_eq!(saved.refresh_token.expose(), "refresh-2");
    assert_eq!(saved.expires_at, clock() + 600);
    assert_eq!(saved.id_token, "idt", "kept when the server sends none");
    assert!(saved.scopes.iter().any(|s| s == REQUIRED_SCOPE));
}

#[test]
fn chatgpt_second_401_is_reported() {
    let url = serve(|mut c, r| {
        if r.request_line().starts_with("POST /token ") {
            respond(&mut c, 200, JSON, "", r#"{"access_token":"tok-2"}"#);
        } else {
            respond(&mut c, 401, JSON, "", r#"{"error":{"message":"no"}}"#);
        }
    });
    let store = Arc::new(MemoryTokenStore::with(record("tok-1", clock() + 3600)));
    let e = chatgpt(store, &url).1.complete(&hello_request("m"), CancelToken::new()).unwrap_err();
    assert_eq!(e, ProviderError::Auth("no".into()));
}

#[test]
fn chatgpt_plan_refusals_are_asked_once_and_never_sign_in_again() {
    for (status, code, want) in [
        (429, "subscription_sharing_usage_limit_exceeded", PlanProblem::UsageLimit),
        (403, "subscription_sharing_usage_limit_exceeded", PlanProblem::UsageLimit),
        (401, "subscription_sharing_user_not_eligible", PlanProblem::NotEligible),
        (403, "subscription_sharing_user_not_eligible", PlanProblem::NotEligible),
        (400, "subscription_sharing_unsupported_capability", PlanProblem::Unsupported),
    ] {
        let body = format!(r#"{{"error":{{"code":"{code}","message":"No."}}}}"#);
        let (url, seen) = serve_fixed(status, JSON, "", body);
        let store = Arc::new(MemoryTokenStore::with(record("tok", clock() + 3600)));
        let e = chatgpt(store.clone(), &url).1.complete(&hello_request("m"), CancelToken::new()).unwrap_err();
        assert_eq!(plan_problem(&e.to_string()), Some(want), "{e:?}");
        assert_eq!(matches!(e, ProviderError::RateLimited { hard: true, .. }), want == PlanProblem::UsageLimit);
        assert_eq!(seen.lock().unwrap().len(), 1, "{status} {code}");
        assert!(store.load().unwrap().is_some(), "still signed in");
    }
}

#[test]
fn chatgpt_without_models_sends_no_request() {
    let (url, seen) = serve_fixed(200, JSON, "", r#"{"models":[{"slug":"x","visibility":"hide"}]}"#.into());
    let store = Arc::new(MemoryTokenStore::with(record("tok", clock() + 3600)));
    let e = chatgpt(store, &url).1.complete(&hello_request(""), CancelToken::new()).unwrap_err();
    assert_eq!(plan_problem(&e.to_string()), Some(PlanProblem::NoModels), "{e:?}");
    let asked: Vec<String> = seen.lock().unwrap().iter().map(|r| r.request_line().to_string()).collect();
    assert!(asked.len() == 1 && asked[0].contains("/models"), "{asked:?}");
}

#[test]
fn chatgpt_refresh_rules() {
    // Fresh token: no request at all. Within 2 min of expiry: refresh, keeping the refresh token.
    let (url, seen) = serve_fixed(200, JSON, "", r#"{"access_token":"new"}"#.into());
    let store = Arc::new(MemoryTokenStore::with(record("old", clock() + 121)));
    let (auth, _) = chatgpt(store, &url);
    assert_eq!(auth.access_token(&CancelToken::new()).unwrap(), "old");
    assert!(seen.lock().unwrap().is_empty());

    let store = Arc::new(MemoryTokenStore::with(record("old", clock() + 120)));
    let (auth, _) = chatgpt(store.clone(), &url);
    assert_eq!(auth.access_token(&CancelToken::new()).unwrap(), "new");
    let saved = store.load().unwrap().unwrap();
    assert_eq!(saved.refresh_token.expose(), "refresh+1");
    assert_eq!(saved.expires_at, clock() + 3600);
}

#[test]
fn chatgpt_dead_session_is_cleared_but_outage_is_not() {
    let (url, _) = serve_fixed(400, JSON, "", r#"{"error":"invalid_grant","error_description":"gone"}"#.into());
    let store = Arc::new(MemoryTokenStore::with(record("old", 0)));
    let (auth, _) = chatgpt(store.clone(), &url);
    assert!(matches!(auth.access_token(&CancelToken::new()), Err(ProviderError::Auth(_))));
    assert!(store.load().unwrap().is_none());

    let (url, _) = serve_fixed(500, JSON, "", "{}".into());
    let store = Arc::new(MemoryTokenStore::with(record("old", 0)));
    let (auth, _) = chatgpt(store.clone(), &url);
    assert!(matches!(auth.access_token(&CancelToken::new()), Err(ProviderError::Server { .. })));
    assert!(store.load().unwrap().is_some());
}

#[test]
fn chatgpt_not_signed_in_scope_and_stub() {
    let empty = Arc::new(MemoryTokenStore::default());
    let (_, p) = chatgpt(empty, "http://127.0.0.1:1");
    let e = p.complete(&hello_request("m"), CancelToken::new()).unwrap_err();
    assert!(matches!(e, ProviderError::Auth(_)), "{e:?}");
    // A browser that will not open ends the sign-in; nothing is launched here.
    let failing = ChatGptAuth::new(Arc::new(MemoryTokenStore::default())).with_primary_listen_port(0);
    let result = failing.sign_in_with(|_| Err("no browser".into()));
    assert!(matches!(result, Err(ProviderError::Unavailable(_))));

    let mut no_scope = record("tok", clock() + 3600);
    no_scope.scopes = vec!["openid".into()];
    let (auth, _) = chatgpt(Arc::new(MemoryTokenStore::with(no_scope)), "http://127.0.0.1:1");
    assert!(matches!(auth.access_token(&CancelToken::new()), Err(ProviderError::Auth(_))));
    assert!(!format!("{:?}", record("SECRET", 0)).contains("SECRET"));
}

#[test]
fn chatgpt_models_only_listed_ones() {
    let body = r#"{"models":[{"slug":"gpt-5","display_name":"GPT-5","visibility":"list"},
        {"slug":"hidden","visibility":"hide"},{"id":"gpt-5-mini","visibility":"list"}]}"#;
    let (url, seen) = serve_fixed(200, JSON, "", body.into());
    let store = Arc::new(MemoryTokenStore::with(record("tok", clock() + 3600)));
    let m = chatgpt(store, &url).1.list_models().unwrap();
    assert_eq!(m.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gpt-5", "gpt-5-mini"]);
    assert_eq!(pick_default_model(&m).unwrap().id, "gpt-5-mini");
    assert_eq!(seen.lock().unwrap()[0].header("authorization").as_deref(), Some("Bearer tok"));
}

// ---- Claude Code (stub script instead of the CLI) --------------------------

/// A `.cmd` that stands in for `claude`; `out.jsonl` sits next to it.
fn stub(name: &str, script: &str, out: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("echo-stub-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cmd = dir.join("claude.cmd");
    std::fs::write(&cmd, format!("@echo off\r\n{script}\r\n")).unwrap();
    std::fs::write(dir.join("out.jsonl"), out).unwrap();
    (dir, cmd)
}

const CLAUDE_OUT: &str = concat!(
    "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\"}\n",
    "{\"type\":\"stream_event\",\"event\":{\"type\":\"message_start\",\"message\":{}}}\n",
    "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Привіт, \"}}}\n",
    "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"світе\"}}}\n",
    "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Привіт, світе\"}]}}\n",
    "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Привіт, світе\",\"usage\":{\"input_tokens\":3,\"output_tokens\":6}}\n",
);

#[test]
fn claude_code_stream_and_errors() {
    let (dir, cmd) = stub("ok", "type \"%~dp0out.jsonl\"", CLAUDE_OUT);
    let r = ClaudeCodeProvider::with_program(&cmd).complete(&hello_request("sonnet"), CancelToken::new()).unwrap();
    assert_eq!(r.text, "Привіт, світе", "partial deltas, not repeated by the assistant message");
    assert_eq!(r.usage, usage(3, 6));

    let out = "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"Not logged in · Please run /login\"}\n";
    let (dir2, cmd) = stub("auth", "type \"%~dp0out.jsonl\"", out);
    let e = ClaudeCodeProvider::with_program(&cmd).complete(&hello_request(""), CancelToken::new()).unwrap_err();
    assert!(matches!(e, ProviderError::Auth(_)), "{e:?}");

    let (dir3, cmd) = stub("crash", "echo boom 1>&2\r\nexit /b 3", "");
    let e = ClaudeCodeProvider::with_program(&cmd).complete(&hello_request(""), CancelToken::new()).unwrap_err();
    assert!(matches!(&e, ProviderError::Protocol(m) if m.contains('3') && m.contains("boom")), "{e:?}");

    let e = ClaudeCodeProvider::with_program(dir.join("absent.exe"))
        .complete(&hello_request(""), CancelToken::new())
        .unwrap_err();
    assert!(matches!(e, ProviderError::Network(_)), "{e:?}");

    for d in [dir, dir2, dir3] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn claude_code_cancel_kills_the_process_tree() {
    // `ping` is a grandchild; if it survived, the script would leave a marker.
    let script = "type \"%~dp0out.jsonl\"\r\nping -n 4 127.0.0.1 >nul\r\necho x > \"%~dp0survived\"";
    let delta = "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}}\n";
    let (dir, cmd) = stub("cancel", script, delta);
    let cancel = CancelToken::new();
    let rx = ClaudeCodeProvider::with_program(&cmd).stream(&hello_request(""), cancel.clone());
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), StreamEvent::Delta("a".into()));
    let t = Instant::now();
    cancel.cancel();
    assert_eq!(drain(&rx), [StreamEvent::Error(HttpError::Cancelled)]);
    assert!(t.elapsed() < Duration::from_secs(3));
    thread::sleep(Duration::from_secs(5));
    assert!(!dir.join("survived").exists(), "the child tree was not killed");
    let _ = std::fs::remove_dir_all(dir);
}

/// `taskkill /T` follows parent links, so it missed a helper whose parent had already ended.
#[test]
fn claude_code_cancel_reaches_an_orphaned_helper() {
    // The middle `cmd` ends at once and leaves `late.cmd` without a parent.
    let script = "cmd /c start \"\" /b cmd /c \"%~dp0late.cmd\" >nul 2>&1\r\ntype \"%~dp0out.jsonl\"\r\nping -n 30 127.0.0.1 >nul";
    let delta = "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}}\n";
    let (dir, cmd) = stub("orphan", script, delta);
    std::fs::write(dir.join("late.cmd"), "@ping -n 4 127.0.0.1 >nul\r\n@echo x > \"%~dp0survived\"\r\n").unwrap();
    let cancel = CancelToken::new();
    let rx = ClaudeCodeProvider::with_program(&cmd).stream(&hello_request(""), cancel.clone());
    assert_eq!(rx.recv_timeout(Duration::from_secs(30)).unwrap(), StreamEvent::Delta("a".into()));
    cancel.cancel();
    assert_eq!(drain(&rx), [StreamEvent::Error(HttpError::Cancelled)]);
    thread::sleep(Duration::from_secs(6));
    assert!(!dir.join("survived").exists(), "the orphaned helper was not killed");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn claude_code_silent_child_times_out() {
    let (dir, cmd) = stub("idle", "ping -n 10 127.0.0.1 >nul", "");
    let p = ClaudeCodeProvider::with_program(&cmd).with_idle_timeout(Duration::from_millis(400));
    let e = p
        .complete(&ChatRequest { messages: vec![Message::user("x")], ..Default::default() }, CancelToken::new())
        .unwrap_err();
    assert_eq!(e, ProviderError::Timeout);
    let _ = std::fs::remove_dir_all(dir);
}
