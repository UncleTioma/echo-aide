//! The pill's query path with fake providers: no network, no keys.

use super::*;
use echo_brain::http::HttpError;
use echo_brain::router::ActionResult;
use echo_core::{
    catalog::{CatalogEntry, CatalogKind, Launch},
    commands::{Action as ConfigAction, ExecPlan, Validated},
    slash::SlashCommand,
    widgets::{TermStatus, Widget},
};
use echo_core::{
    projects::{AliasKind, UserAlias},
    slash::ScreenMode,
};
use std::path::PathBuf;

/// What one provider plays back.
#[derive(Clone)]
struct Fake {
    deltas: Vec<&'static str>,
    fail: bool,
    seen: Arc<Mutex<Vec<String>>>,
}

fn fake(deltas: &[&'static str]) -> Fake {
    Fake { deltas: deltas.to_vec(), fail: false, seen: Arc::default() }
}

impl Provider for Fake {
    fn id(&self) -> &str {
        "fake"
    }
    fn stream(&self, req: &ChatRequest, _cancel: CancelToken) -> Receiver<ChatEvent> {
        self.seen.lock().unwrap().push(format!("{:?}", req.messages));
        let (tx, rx) = mpsc::channel();
        for delta in &self.deltas {
            tx.send(StreamEvent::Delta((*delta).into())).unwrap();
        }
        let end = if self.fail {
            StreamEvent::Error(HttpError::Network("connection refused".into()))
        } else {
            StreamEvent::Done { usage: None }
        };
        tx.send(end).unwrap();
        rx
    }
    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(Vec::new())
    }
}

fn run(text: &str, settings: Settings, plays: Vec<(&'static str, Fake)>) -> (Outcome, Vec<Piece>) {
    let (outcome, _, seen) = run_noted(text, settings, plays);
    (outcome, seen)
}

fn run_noted_with_history(
    text: &str,
    voice: bool,
    history: &[ChatMessage],
    settings: Settings,
    plays: Vec<(&'static str, Fake)>,
) -> (Outcome, String, Vec<Piece>) {
    let factory: Factory = Arc::new(move |name, _| {
        let play = plays.iter().find(|p| p.0 == name).ok_or_else(|| format!("no key for {name}"))?;
        Ok(Arc::new(play.1.clone()) as Arc<dyn Provider>)
    });
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let sink: Pieces = Arc::new(move |p| log.lock().unwrap().push(p));
    let query = Query {
        text,
        voice,
        settings: &settings,
        factory: &factory,
        apps: &[],
        projects: &[],
        workflows: &[],
        history,
    };
    let (outcome, notice) = run_query(query, sink, &CancelToken::new());
    let seen = std::mem::take(&mut *seen.lock().unwrap());
    (outcome, notice, seen)
}

#[test]
fn ask_reaches_the_model_on_the_pill_even_when_the_question_reads_like_a_command() {
    for line in ["/ask why is the sky blue", "/ask 2+2"] {
        let (outcome, _, _) = run_noted_with_history(line, false, &[], settings(), vec![("gemini", fake(&["ok"]))]);
        match outcome {
            Outcome::Text(said) => assert!(!said.is_empty(), "{line}"),
            Outcome::Run(action) => assert!(!matches!(action, slash::Action::AskAi { .. }), "{line}"),
            other => panic!("{line}: {other:?}"),
        }
    }
}

fn run_noted(text: &str, settings: Settings, plays: Vec<(&'static str, Fake)>) -> (Outcome, String, Vec<Piece>) {
    run_noted_with_history(text, false, &[], settings, plays)
}

fn settings() -> Settings {
    Settings { ai_provider: "gemini".into(), fallback_provider: "ollama".into(), ..Settings::default() }
}

fn text(s: &str) -> Piece {
    Piece::Text(s.into())
}

#[test]
fn an_answer_streams_and_ends_with_the_whole_text() {
    let play = fake(&["Because ", "of ", "scattering."]);
    let (outcome, seen) = run("why is the sky blue", settings(), vec![("gemini", play)]);
    assert_eq!(seen, [text("Because "), text("of "), text("scattering.")]);
    assert_eq!(outcome, Outcome::Text("Because of scattering.".into()));
}

#[test]
fn a_command_reply_is_not_shown_while_it_streams() {
    let play = fake(&["{\"answer\":", "\"x\"}"]);
    let (_, seen) = run("why is the sky blue", settings(), vec![("gemini", play)]);
    assert!(seen.is_empty(), "{seen:?}");
}

#[test]
fn a_failing_primary_keeps_its_partial_answer_and_the_fallback_goes_on() {
    let broken = Fake { fail: true, ..fake(&["half "]) };
    let plays = vec![("gemini", broken), ("ollama", fake(&["whole answer"]))];
    let (outcome, notice, seen) = run_noted("why is the sky blue", settings(), plays);
    let ollama = provider::label("ollama").to_string();
    assert_eq!(seen, [text("half "), Piece::Switched(ollama.clone()), text("whole answer")]);
    assert_eq!(outcome, Outcome::Text("whole answer".into()));
    let head = format!("Answered by fallback {ollama} · {}: ", provider::label("gemini"));
    assert!(notice.starts_with(&head) && notice.contains("connection refused"), "{notice}");
}

#[test]
fn a_primary_that_answers_has_no_notice_and_a_missing_key_is_named() {
    let (_, notice, seen) = run_noted("why is the sky blue", settings(), vec![("gemini", fake(&["yes"]))]);
    assert_eq!((notice.as_str(), seen), ("", vec![text("yes")]));
    let (_, notice, seen) = run_noted("why is the sky blue", settings(), vec![("ollama", fake(&["ok"]))]);
    assert!(notice.contains("no key for gemini"), "{notice}");
    assert_eq!(seen, [text("ok")]);
}

#[test]
fn an_unavailable_detector_and_a_fallback_are_both_noted() {
    let trail = Trail {
        answered_by: "ollama".into(),
        failure: "Gemini: rate limit".into(),
        warning: "masked".into(),
        ..Trail::default()
    };
    let got = notice(&trail, "gemini", &Outcome::Text("x".into()));
    assert_eq!(got, format!("Answered by fallback {} · Gemini: rate limit · masked", provider::label("ollama")));
    assert_eq!(notice(&trail, "gemini", &Outcome::Failed("Gemini: rate limit".into())), "masked");
}

#[test]
fn private_data_is_masked_for_the_cloud_and_restored_in_the_answer() {
    let play = fake(&["wrote to [EMA", "IL_1] today"]);
    let sent = play.seen.clone();
    let s = Settings { privacy_anonymize: true, ..settings() };
    let (outcome, seen) = run("tell me about bob@example.com please", s, vec![("gemini", play)]);
    let sent = sent.lock().unwrap();
    assert!(!sent.is_empty() && sent.iter().all(|m| !m.contains("bob@example.com") && m.contains("[EMAIL_1]")));
    assert_eq!(outcome, Outcome::Text("wrote to bob@example.com today".into()));
    assert_eq!(seen, [text("wrote to "), text("bob@example.com today")]);
}

#[test]
fn calc_needs_no_provider_and_a_question_does() {
    let (outcome, _) = run("/calc 2+2", settings(), vec![]);
    assert!(matches!(&outcome, Outcome::Run(slash::Action::Calc { .. })), "{outcome:?}");
    let (outcome, _) = run("why is the sky blue", settings(), vec![]);
    assert!(matches!(&outcome, Outcome::Failed(m) if m.contains("no key for gemini")), "{outcome:?}");
}

#[test]
fn launches_are_returned_not_performed() {
    let (outcome, _) = run("/wt", settings(), vec![]);
    assert_eq!(outcome, Outcome::Run(slash::Action::OpenTerminal));
}

#[test]
fn widget_and_whitelist_commands_run_locally_without_llm() {
    for (cmd, check) in [
        (
            "/timer 5m Tea",
            Box::new(|a: &slash::Action| matches!(a, slash::Action::StartTimer(_)))
                as Box<dyn Fn(&slash::Action) -> bool>,
        ),
        ("/stats", Box::new(|a| matches!(a, slash::Action::ShowStats))),
        ("/quota", Box::new(|a| matches!(a, slash::Action::ShowQuota { .. }))),
        ("/model", Box::new(|a| matches!(a, slash::Action::ShowModel))),
        ("/wintheme", Box::new(|a| matches!(a, slash::Action::SetWindowsTheme { .. }))),
        ("/pass 16", Box::new(|a| matches!(a, slash::Action::GeneratePassword { length: 16 }))),
        ("/ip 192.168.1.1/24", Box::new(|a| matches!(a, slash::Action::IpCalc { .. }))),
        ("/news it", Box::new(|a| matches!(a, slash::Action::ShowNews { .. }))),
        ("/screen", Box::new(|a| matches!(a, slash::Action::ScreenCapture { mode: slash::ScreenMode::Screen }))),
        (
            "/ping 8.8.8.8",
            Box::new(|a| matches!(a, slash::Action::Whitelisted(v) if v.name == "ping" && !v.requires_confirm)),
        ),
    ] {
        let (outcome, _) = run(cmd, settings(), vec![]);
        match outcome {
            Outcome::Run(ref action) => assert!(check(action), "unexpected action for {cmd}: {action:?}"),
            other => panic!("expected Outcome::Run for {cmd}, got {other:?}"),
        }
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-pill-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn pill_second_question_and_voice_receive_prior_history_and_persist() {
    let dir = temp_dir("history");
    let play1 = fake(&["I will remember mug is blue."]);
    let sent1 = play1.seen.clone();
    let (o1, _, _) = run_noted_with_history("My favorite mug is blue", false, &[], settings(), vec![("gemini", play1)]);
    let Outcome::Text(a1) = o1 else { panic!("expected text") };
    assert!(!sent1.lock().unwrap().is_empty());

    let sid = persist_exchange(&dir, "", "My favorite mug is blue", &a1, false, "gemini").unwrap();
    let mut kept = None;
    let store = chat_store(&mut kept, &dir).unwrap();
    let sess = store.get_active_session().unwrap();
    assert_eq!(sess.id, sid);
    assert_eq!(sess.messages.len(), 2);
    assert!(!sess.messages[0].is_voice);

    let play2 = fake(&["Your mug is blue."]);
    let sent2 = play2.seen.clone();
    let (o2, _, _) = run_noted_with_history(
        "What color is my favorite mug?",
        false,
        &sess.messages,
        settings(),
        vec![("gemini", play2)],
    );
    let Outcome::Text(a2) = o2 else { panic!("expected text") };
    let recorded = sent2.lock().unwrap().join("\n");
    assert!(recorded.contains("My favorite mug is blue"), "{recorded}");
    assert!(recorded.contains("I will remember mug is blue."), "{recorded}");
    assert!(recorded.contains("What color is my favorite mug?"), "{recorded}");

    persist_exchange(&dir, &sid, "What color is my favorite mug?", &a2, false, "gemini").unwrap();
    let play3 = fake(&["Heard it clearly."]);
    let sent3 = play3.seen.clone();
    let sess2 = store.get_session(&sid).unwrap();
    let (o3, _, _) = run_noted_with_history("Say again", true, &sess2.messages, settings(), vec![("gemini", play3)]);
    let Outcome::Text(a3) = o3 else { panic!("expected voice text") };
    assert!(sent3.lock().unwrap().join("\n").contains("What color is my favorite mug?"));
    persist_exchange(&dir, &sid, "Say again", &a3, true, "gemini").unwrap();
    let sess3 = store.get_session(&sid).unwrap();
    assert_eq!(sess3.messages.len(), 6);
    assert!(sess3.messages[4].is_voice);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pill_history_masks_private_entities_skips_errors_summarizes_widgets_and_trims() {
    let play = fake(&["Contacted [EMAIL_1] after widget"]);
    let sent = play.seen.clone();
    let mut s = settings();
    s.privacy_anonymize = true;
    s.chat_history_limit = 10;

    let widget_json =
        serde_json::to_string(&Widget::Calculator { expression: "2+2".into(), result: Some("4".into()) }).unwrap();
    let mut history = vec![
        ChatMessage {
            role: "user".into(),
            content: "old dropped message".into(),
            kind: "text".into(),
            ..Default::default()
        },
        ChatMessage {
            role: "assistant".into(),
            content: "error ignored".into(),
            kind: "error".into(),
            ..Default::default()
        },
    ];
    for i in 0..8 {
        history.push(ChatMessage {
            role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
            content: format!("filler turn {i}"),
            kind: "text".into(),
            ..Default::default()
        });
    }
    history.push(ChatMessage {
        role: "user".into(),
        content: "email alice@example.com".into(),
        kind: "text".into(),
        ..Default::default()
    });
    history.push(ChatMessage {
        role: "assistant".into(),
        content: widget_json,
        kind: "widget".into(),
        ..Default::default()
    });

    let (outcome, _, _) =
        run_noted_with_history("follow up with alice@example.com", false, &history, s, vec![("gemini", play)]);
    assert_eq!(outcome, Outcome::Text("Contacted alice@example.com after widget".into()));
    let payload = sent.lock().unwrap().join("\n");
    assert!(!payload.contains("alice@example.com"), "raw email leaked: {payload}");
    assert!(!payload.contains("old dropped message"), "history limit exceeded: {payload}");
    assert!(!payload.contains("error ignored"), "error message leaked: {payload}");
    assert!(payload.contains("[EMAIL_1]"), "placeholder missing: {payload}");
    assert!(payload.contains("2+2"), "widget summary missing: {payload}");
}

#[test]
fn requires_confirm_never_executes_directly_on_any_surface() {
    let dir = temp_dir("confirm");
    let catalog = vec![CatalogEntry {
        id: "notepad".into(),
        name: "Notepad".into(),
        kind: CatalogKind::Programs,
        launch: Launch::Exe { path: "notepad.exe".into() },
        icon_source: None,
        keywords: vec![],
        aliases: vec![],
    }];
    let aliases = AliasStore::in_data_dir(&dir);

    let exec_gated = slash::Action::Whitelisted(Validated {
        origin: echo_core::commands::ActionOrigin::User,
        name: "danger".into(),
        action: ConfigAction::Exec {
            plan: ExecPlan {
                program: "cmd.exe".into(),
                args: vec!["/c".into(), "echo".into(), "hi".into()],
                line_filter: None,
            },
        },
        preview: "cmd.exe /c echo hi".into(),
        requires_confirm: true,
    });
    for surface in [Surface::Chat, Surface::Pill, Surface::Spotlight] {
        let res = slash_exec::execute_action(exec_gated.clone(), "/danger", surface, &dir, &catalog, &aliases, false);
        match res {
            ActionExec::Widget { widget, effect, .. } => {
                assert!(effect.is_none(), "confirm-gated exec must not start an effect on {surface:?}");
                assert!(matches!(*widget, Widget::Terminal { status: TermStatus::Ready, .. }));
            }
            other => panic!("expected Ready confirmation widget on {surface:?}, got {other:?}"),
        }
    }

    let widget_gated = slash::Action::Whitelisted(Validated {
        origin: echo_core::commands::ActionOrigin::User,
        name: "rdp".into(),
        action: ConfigAction::Widget { args: [("host".into(), "10.0.0.5".into())].into_iter().collect() },
        preview: "rdp 10.0.0.5".into(),
        requires_confirm: true,
    });
    for surface in [Surface::Chat, Surface::Pill, Surface::Spotlight] {
        let res =
            slash_exec::execute_action(widget_gated.clone(), "/rdp 10.0.0.5", surface, &dir, &catalog, &aliases, false);
        assert!(matches!(res, ActionExec::Widget { effect: None, .. }), "gated widget must wait on {surface:?}");
    }

    // What the router validated stays gated: nothing turns it into another command.
    for gated in [exec_gated, widget_gated] {
        let slash::Action::Whitelisted(valid) = gated else { unreachable!() };
        let result = ActionResult { command_name: valid.name.clone(), validated: Some(valid), ..Default::default() };
        let action = slash_exec::action_from_result(&result, &RunContext::default()).unwrap().unwrap();
        assert!(slash::is_confirmation_gated(&action), "{action:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn whitelist_widget_commands_typed_as_slash_lines_show_their_widget() {
    let dir = temp_dir("normalize");
    let aliases = AliasStore::in_data_dir(&dir);
    let run = |line: &str| slash_exec::run_line(line, &dir, &[], &aliases).unwrap();
    assert!(matches!(run("/hardware"), slash::Action::ShowStats));
    assert!(matches!(run("/open_map Kyiv"), slash::Action::Map { query: Some(q) } if q == "Kyiv"));
    assert!(matches!(run("/capture"), slash::Action::ScreenCapture { .. }));
    // The chat asks without the app list first: these have to be asked again with it.
    for line in ["/start notepad", "/open services", "/open notepad"] {
        assert!(slash_exec::needs_catalog(&run(line)), "{line}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_plain_capture_request_is_handed_over_as_the_command() {
    let dir = temp_dir("capture");
    let aliases = AliasStore::in_data_dir(&dir);
    let action = slash::Action::ScreenCapture { mode: ScreenMode::Ocr };
    for (asked, line) in [("read this", "/ocr read this"), ("/ocr", "/ocr")] {
        let exec = slash_exec::execute_action(action.clone(), asked, Surface::Pill, &dir, &[], &aliases, false);
        assert!(matches!(&exec, ActionExec::HandOffChat(l) if l == line), "{exec:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_generated_password_is_not_written_into_the_chat() {
    let (mut widget, _) = Widget::from_action(&slash::Action::GeneratePassword { length: 16 }, 0).unwrap();
    widget.apply(echo_core::widgets::Update::Password(Ok("hunter2-secret".into())));
    assert!(!remembered(&widget).contains("hunter2-secret"));
}

fn sample_catalog_line(cmd: &SlashCommand) -> String {
    let bare = cmd.name.trim_start_matches('/');
    let head = bare.split_whitespace().next().unwrap_or(bare);
    if cmd.name.contains(' ') {
        return if cmd.example.trim().starts_with('/') { cmd.example.trim().to_string() } else { cmd.name.clone() };
    }
    match head {
        "ask" => "/ask why is the sky blue".into(),
        "open_app" => "/open_app notepad".into(),
        "project" | "code" | "cursor" | "windsurf" | "antigravity" | "zed" | "idea" | "pycharm" | "webstorm"
        | "goland" | "rustrover" | "clion" | "rider" => format!("/{head} echo_assistant"),
        "rdp" => "/rdp 10.0.0.5".into(),
        "ping" => "/ping 8.8.8.8".into(),
        "tracert" => "/tracert 8.8.8.8".into(),
        "nslookup" => "/nslookup example.com".into(),
        "netstat_port" => "/netstat_port 443".into(),
        "curl_head" => "/curl_head https://example.com".into(),
        "open_map" => "/open_map Kyiv".into(),
        "capture" => "/capture".into(),
        "whois" => "/whois example.com".into(),
        "port" => "/port 443".into(),
        "service" => "/service wuauserv".into(),
        "kill" => "/kill notepad".into(),
        "model" => "/model".into(),
        "wintheme" => "/wintheme dark".into(),
        "quota" => "/quota chatgpt".into(),
        "find" => "/find main.rs".into(),
        "calc" => "/calc 2+2".into(),
        "currency" => "/currency 100 usd uah".into(),
        "crypto" => "/crypto btc".into(),
        "weather" => "/weather Kyiv".into(),
        "timer" => "/timer 5m Tea".into(),
        "remind" => "/remind 5m Call".into(),
        "stopwatch" => "/stopwatch start".into(),
        "pass" => "/pass 16".into(),
        "ip" => "/ip 192.168.1.1/24".into(),
        "news" => "/news it".into(),
        "map" => "/map Kyiv".into(),
        "record" => "/record start".into(),
        "export" => "/export md".into(),
        "screen" => "/screen".into(),
        "ocr" => "/ocr".into(),
        "workflow" => "/workflow".into(),
        _ if cmd.example.trim().starts_with('/') => cmd.example.trim().to_string(),
        other => format!("/{other}"),
    }
}

#[test]
fn catalog_commands_run_on_chat_pill_spotlight_and_voice_without_stub_errors() {
    let dir = temp_dir("matrix");
    let catalog = vec![
        CatalogEntry {
            id: "notepad".into(),
            name: "Notepad".into(),
            kind: CatalogKind::Programs,
            launch: Launch::Exe { path: "notepad.exe".into() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        },
        CatalogEntry {
            id: "echo_assistant".into(),
            name: "echo_assistant".into(),
            kind: CatalogKind::Project,
            launch: Launch::Project { path: dir.to_string_lossy().into_owned(), project_type: "rust".into() },
            icon_source: None,
            keywords: vec![],
            aliases: vec![],
        },
    ];
    let mut aliases = AliasStore::in_data_dir(&dir);
    let wf1 = UserAlias {
        name: "WF1".into(),
        alias: "wf1".into(),
        kind: AliasKind::Url,
        target: "https://example.com".into(),
        ..Default::default()
    };
    aliases.save_alias(wf1, "2026-12-27T10:00:00Z", None).unwrap();
    let (apps, projects) = slash_exec::split_catalog(&catalog);
    let workflows = slash_exec::all_workflows(&dir, &aliases);

    let mut seen_names = std::collections::HashSet::new();
    let mut lines: Vec<(String, String)> = slash::full_catalog(
        Some(slash::builtin_commands()),
        slash::CatalogExtras { projects: &projects, workflows: &workflows },
    )
    .into_iter()
    .filter(|cmd| seen_names.insert(cmd.name.clone()))
    .map(|cmd| {
        let line = sample_catalog_line(&cmd);
        (cmd.name, line)
    })
    .collect();
    for extra in [
        ("/ask", "/ask hello"),
        ("/export", "/export md"),
        ("/rdp", "/rdp 10.0.0.5"),
        ("/open_app", "/open_app notepad"),
    ] {
        if seen_names.insert(extra.0.to_string()) {
            lines.push((extra.0.to_string(), extra.1.to_string()));
        }
    }

    for (name, line) in &lines {
        if echo_core::chat::export::parse_command(line).is_some() {
            let factory: Factory = Arc::new(|_, _| Err("unused".into()));
            let q = Query {
                text: line,
                voice: false,
                settings: &settings(),
                factory: &factory,
                apps: &apps,
                projects: &projects,
                workflows: &workflows,
                history: &[],
            };
            let (out, _) = run_query(q, Arc::new(|_| {}), &CancelToken::new());
            assert!(matches!(out, Outcome::HandOffChat(_)), "export must hand off for {name}: {out:?}");
            continue;
        }
        let action = slash_exec::run_line(line, &dir, &catalog, &aliases)
            .unwrap_or_else(|e| panic!("slash_exec::run_line failed for {name} ({line}): {e}"));
        let expect_honest_chatgpt_unavailable = name == "/model chatgpt";
        for surface in [Surface::Chat, Surface::Pill, Surface::Spotlight] {
            let exec = slash_exec::execute_action(action.clone(), line, surface, &dir, &catalog, &aliases, false);
            if let ActionExec::Failed(msg) = &exec {
                assert!(!msg.contains("yet"), "stub error for {name} ({line}) on {surface:?}: {msg}");
                if !expect_honest_chatgpt_unavailable || !msg.contains("ChatGPT OAuth") {
                    panic!("command {name} ({line}) failed on {surface:?}: {msg}");
                }
            }
        }

        let factory: Factory = Arc::new(|prov, _| {
            if prov == "gemini" {
                Ok(Arc::new(fake(&["spoken answer"])) as Arc<dyn Provider>)
            } else {
                Err("no key".into())
            }
        });
        let voice_q = Query {
            text: line,
            voice: true,
            settings: &settings(),
            factory: &factory,
            apps: &apps,
            projects: &projects,
            workflows: &workflows,
            history: &[],
        };
        let (v_out, _) = run_query(voice_q, Arc::new(|_| {}), &CancelToken::new());
        match v_out {
            Outcome::Failed(msg) => panic!("command {name} ({line}) failed on Voice: {msg}"),
            Outcome::Run(act) => {
                let exec = slash_exec::execute_action(act, line, Surface::Pill, &dir, &catalog, &aliases, false);
                if let ActionExec::Failed(msg) = &exec {
                    assert!(!msg.contains("yet"), "stub error on Voice for {name} ({line}): {msg}");
                    if !expect_honest_chatgpt_unavailable || !msg.contains("ChatGPT OAuth") {
                        panic!("voice follow-up for {name} ({line}) failed: {msg}");
                    }
                }
            }
            Outcome::Text(said) => assert!(!said.trim().is_empty(), "silent voice answer for {name} ({line})"),
            Outcome::HandOffChat(_) => {}
        }
    }

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn model_action_policy_survives_every_surface() {
    use echo_core::commands::{ActionOrigin, CommandsConfig};
    let dir = temp_dir("model-confirmation");
    let aliases = AliasStore::in_data_dir(&dir);
    let config = CommandsConfig::builtin();
    for (name, key, value) in
        [("browser", "url", "example.com"), ("rdp", "host", "desktop.example.com"), ("ping", "target", "example.com")]
    {
        let args = [(key.into(), value.into())].into_iter().collect();
        let valid = config.validate_from(name, &args, ActionOrigin::Model).unwrap();
        let result = ActionResult { validated: Some(valid), ..Default::default() };
        let action = slash_exec::action_from_result(&result, &RunContext::default()).unwrap().unwrap();
        assert!(matches!(&action, slash::Action::Whitelisted(v) if v.origin == ActionOrigin::Model));
        for surface in [Surface::Chat, Surface::Pill, Surface::Spotlight] {
            let result = slash_exec::execute_action(action.clone(), "", surface, &dir, &[], &aliases, false);
            let ActionExec::Widget { mut widget, effect, .. } = result else { panic!("confirmation card required") };
            assert_eq!(effect, None);
            let card = widget.card(0);
            let (_, cmd) = card.buttons.first().unwrap();
            assert!(widget.press(cmd, 0).is_some());
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}
