use echo_core::chat::*;

fn msg(content: &str) -> ChatMessage {
    ChatMessage { content: content.into(), ..Default::default() }
}

#[test]
fn trim_chat_history_go_cases() {
    let mut history: Vec<_> = (1..=80).map(|i| msg(&i.to_string())).collect();
    history.extend([msg("  "), ChatMessage { kind: "error".into(), ..msg("failure") }]);
    let selected = trim_chat_history(&history, HistoryLimits::default());
    assert_eq!(selected.len(), 50);
    for (i, message) in selected.iter().enumerate() {
        assert_eq!(message.content, (i + 31).to_string());
    }
    assert!(trim_chat_history(&[], HistoryLimits::default()).is_empty());
}

#[test]
fn trim_chat_history_character_budget() {
    let history = [msg("я"), msg(&"а".repeat(10)), msg("  два  "), msg("три")];
    let selected = trim_chat_history(&history, HistoryLimits { max_messages: 4, max_chars: 7 });
    assert_eq!(selected.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(), ["два", "три"]);
    let selected = trim_chat_history(&history, HistoryLimits { max_chars: 2, ..Default::default() });
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].content, "тр");
    assert_eq!(history[3].content, "три");
    let selected = trim_chat_history(&[msg("🙂Їa")], HistoryLimits { max_chars: 2, ..Default::default() });
    assert_eq!(selected[0].content, "🙂Ї");
}

#[test]
fn local_simple_history_character_budget() {
    let mut history = [
        ChatMessage { role: "user".into(), ..msg(&"а".repeat(2000)) },
        ChatMessage { role: "assistant".into(), answered_by: "local".into(), ..msg(&"б".repeat(2000)) },
    ];
    let selected = local_simple_history(&history);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].role, "assistant");
    history[1].answered_by = "openai".into();
    assert!(local_simple_history(&history).is_empty());
    history[1].widget_type = "widget".into();
    assert!(!local_simple_history(&history).is_empty());
}

#[test]
fn provider_limits_and_normalization_match_go() {
    for n in [10, 20, 50, 100, 200] {
        assert_eq!(normalize_history_limit(n), n as usize);
    }
    for n in [-5, 0, 9, 30, 999] {
        assert_eq!(normalize_history_limit(n), 50);
    }
    for provider in ["gemini", "claude", "openai", "chatgpt", "unknown"] {
        assert_eq!(provider_history_limits(provider, 100), HistoryLimits { max_messages: 100, max_chars: 80000 });
    }
    for provider in ["ollama", " LMSTUDIO "] {
        assert_eq!(provider_history_limits(provider, 100), HistoryLimits { max_messages: 20, max_chars: 24000 });
        assert_eq!(provider_history_limits(provider, 10).max_messages, 10);
    }
    assert_eq!(provider_history_limits(" LOCAL ", 200), HistoryLimits { max_messages: 6, max_chars: 3000 });
    let history: Vec<_> = (1..=250).map(|i| msg(&i.to_string())).collect();
    for (provider, count) in [("local", 6), ("ollama", 20), ("openai", 200)] {
        let selected = trim_provider_chat_history(&history, provider, 200);
        assert_eq!(selected.len(), count);
        assert_eq!(selected.last().unwrap().content, "250");
    }
}

#[test]
fn heuristic_title_go_cases() {
    assert_eq!(heuristic_title(""), "New chat");
    assert_eq!(heuristic_title("   \n\t\n  "), "New chat");
    let multi = "\n  \n   Привіт   світ   з   багатьма\tпробілами  \nДругий рядок ігнорується";
    assert_eq!(heuristic_title(multi), "Привіт світ з багатьма пробілами");
    let title = heuristic_title(
        "Це дуже довгий запит українською мовою про налаштування автоматизації робочого середовища розробника",
    );
    assert!(title.chars().count() <= 48);
    assert!(title.ends_with('…'));
    assert!(!title.contains("серед…") && !title.contains("налаштуванн…"));
    assert_eq!(heuristic_title(&"ї".repeat(49)), format!("{}…", "ї".repeat(47)));
    assert_eq!(heuristic_title(&"a".repeat(48)), "a".repeat(48));
}
