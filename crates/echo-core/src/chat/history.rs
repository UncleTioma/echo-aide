use super::ChatMessage;

pub const DEFAULT_HISTORY_LIMIT: usize = 50;
pub const HISTORY_PRESETS: [usize; 5] = [10, 20, 50, 100, 200];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryLimits {
    pub max_messages: usize,
    pub max_chars: usize,
}

pub fn normalize_history_limit(limit: i32) -> usize {
    usize::try_from(limit).ok().filter(|n| HISTORY_PRESETS.contains(n)).unwrap_or(DEFAULT_HISTORY_LIMIT)
}

pub fn provider_history_limits(provider: &str, limit: i32) -> HistoryLimits {
    let limit = normalize_history_limit(limit);
    let (max_messages, max_chars) = match provider.trim().to_lowercase().as_str() {
        "local" => (6, 3_000),
        "ollama" | "lmstudio" => (limit.min(20), 24_000),
        _ => (limit, 80_000),
    };
    HistoryLimits { max_messages, max_chars }
}

pub fn trim_provider_chat_history(history: &[ChatMessage], provider: &str, limit: i32) -> Vec<ChatMessage> {
    trim_chat_history(history, provider_history_limits(provider, limit))
}

pub fn trim_chat_history(history: &[ChatMessage], limits: HistoryLimits) -> Vec<ChatMessage> {
    let max_messages = if limits.max_messages == 0 { DEFAULT_HISTORY_LIMIT } else { limits.max_messages };
    let mut remaining = if limits.max_chars == 0 { 80_000 } else { limits.max_chars };
    let mut selected = Vec::new();
    for original in history.iter().rev() {
        if selected.len() == max_messages {
            break;
        }
        let content = original.content.trim();
        if original.kind == "error" || content.is_empty() {
            continue;
        }
        let mut msg = original.clone();
        msg.content = content.into();
        let chars = content.chars().count();
        if chars > remaining {
            if selected.is_empty() {
                msg.content = content.chars().take(remaining).collect::<String>().trim().into();
                selected.push(msg);
            }
            break;
        }
        selected.push(msg);
        remaining -= chars;
    }
    selected.reverse();
    selected
}

pub fn local_simple_history(history: &[ChatMessage]) -> Vec<ChatMessage> {
    if history
        .iter()
        .rev()
        .find(|m| m.role == "assistant" && (m.kind.is_empty() || m.kind == "text") && m.widget_type.is_empty())
        .is_some_and(|m| m.answered_by != "local")
    {
        return Vec::new();
    }
    trim_provider_chat_history(history, "local", 0)
}
