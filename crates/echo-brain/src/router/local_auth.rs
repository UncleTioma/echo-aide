use crate::llama::LOCAL_MODEL_ID;
use crate::providers::{ChatRequest, Message};
use crate::router::prompts::system_instruction;
use echo_core::i18n::Language;
use serde_json::{json, Value};
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};

pub fn new_local_router_key() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let p0 = RandomState::new().hash_one(seq);
    let p1 = RandomState::new().hash_one(seq ^ 0x9e37_79b9_7f4a_7c15);
    let p2 = RandomState::new().hash_one(seq ^ 0xbf58_476d_1ce4_e5b9);
    let p3 = RandomState::new().hash_one(seq ^ 0x94d0_49bb_1331_11eb);
    format!("{p0:016x}{p1:016x}{p2:016x}{p3:016x}")
}

pub fn same_local_router_endpoint(endpoint: &str, runner_endpoint: &str) -> bool {
    let Some(a) = parse_http_authority(endpoint) else {
        return false;
    };
    let Some(b) = parse_http_authority(runner_endpoint) else {
        return false;
    };
    is_local_host(a.host) && is_local_host(b.host) && a.port == b.port
}

struct ParsedHttp<'a> {
    host: &'a str,
    port: &'a str,
}

fn is_local_host(host: &str) -> bool {
    host == "127.0.0.1" || host == "localhost"
}

fn parse_http_authority(raw: &str) -> Option<ParsedHttp<'_>> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    if authority.starts_with('[') {
        return None;
    }
    if let Some((host, port)) = authority.split_once(':') {
        if host.is_empty() || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let parsed_port: u16 = port.parse().ok()?;
        if parsed_port == 0 {
            return None;
        }
        Some(ParsedHttp { host, port })
    } else {
        Some(ParsedHttp { host: authority, port: "" })
    }
}

pub fn local_warmup_payload(model_id: &str, date_str: &str, lang: Language) -> Value {
    let model = if model_id.trim().is_empty() { LOCAL_MODEL_ID } else { model_id.trim() };
    json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_instruction(date_str, lang) },
            { "role": "user", "content": "привіт" }
        ],
        "max_tokens": 1,
        "cache_prompt": true
    })
}

pub fn local_warmup_request(model_id: &str, date_str: &str, lang: Language) -> ChatRequest {
    let model = if model_id.trim().is_empty() { LOCAL_MODEL_ID } else { model_id.trim() };
    let mut extra = serde_json::Map::new();
    extra.insert("cache_prompt".into(), json!(true));
    ChatRequest {
        model: model.to_string(),
        system: Some(system_instruction(date_str, lang)),
        messages: vec![Message::user("привіт")],
        tools: Vec::new(),
        temperature: None,
        max_tokens: Some(1),
        extra,
    }
}
