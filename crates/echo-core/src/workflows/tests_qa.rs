use super::tests::{MockBackend, TempDir};
use super::*;
use crate::i18n::Language;
use crate::paths::workflows_path;
use crate::slash::{run as run_slash, Action as SlashAction, RunContext};
use std::collections::BTreeMap;

type EchoHandler = Box<dyn FnMut(&str) -> Result<Option<ActionResult>, String>>;
type CommandHandler = Box<dyn FnMut(&CommandRequest) -> Result<TerminalExecResult, String>>;

#[derive(Default)]
struct QaBackend {
    inner: MockBackend,
    custom_echo: Option<EchoHandler>,
    command_handler: Option<CommandHandler>,
}

impl WorkflowBackend for QaBackend {
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
    fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }
    fn run_slash(&mut self, action: &SlashAction, raw_cmd: &str) -> Result<Option<ActionResult>, String> {
        self.inner.slash_calls.push(raw_cmd.to_string());
        if let Some(cb) = self.custom_echo.as_mut() {
            return cb(raw_cmd);
        }
        if let SlashAction::Weather { query } = action {
            let city = match query {
                crate::slash::WeatherQuery::Forecast { city: Some(c) } => c.clone(),
                crate::slash::WeatherQuery::SetDefault { city } => city.clone(),
                _ => "Kyiv".into(),
            };
            return Ok(Some(ActionResult::widget(
                "weather",
                "weather",
                serde_json::json!({ "city": city }),
                format!("Weather in {city}"),
            )));
        }
        Ok(default_slash_action_result(action))
    }
    fn open_project_path(&mut self, path: &str, ide_or_args: &str) -> Result<(), String> {
        self.inner.open_project_path(path, ide_or_args)
    }
    fn open_folder(&mut self, path: &str) -> Result<(), String> {
        self.inner.open_folder(path)
    }
    fn speak(&mut self, phrase: &str) -> Result<(), String> {
        self.inner.speak(phrase)
    }
    fn run_sys_action(&mut self, action: SysAction) -> Result<(), String> {
        self.inner.run_sys_action(action)
    }
    fn run_command(&mut self, req: &CommandRequest) -> Result<TerminalExecResult, String> {
        if let Some(cb) = self.command_handler.as_mut() {
            return cb(req);
        }
        self.inner.run_command(req)
    }
    fn sleep_ms(&mut self, ms: u64) -> bool {
        self.inner.sleep_ms(ms)
    }
}

#[test]
fn ac1_single_echo_cmd_widget_returns_widget() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    ws.save_workflow(WorkflowAlias {
        name: "Quick Calc".into(),
        alias: "quick-calc".into(),
        steps: vec![WorkflowStep {
            kind: StepType::EchoCmd,
            target: "/echo calc 2+2".into(),
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();

    let mut backend = QaBackend::default();
    let res = ws
        .execute_action("id1", "quick-calc", &RunContext::default(), &mut backend, WorkflowHooks::default(), None)
        .unwrap();
    assert_eq!(res.kind, "widget");
    assert_eq!(res.widget_type, "calculator");
    assert!(res.widget_data.is_some());
}

#[test]
fn ac2_multiple_echo_cmd_widgets_execute_in_order_and_return_last_widget() {
    let mut order: Vec<String> = Vec::new();
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    ws.save_workflow(WorkflowAlias {
        name: "Multi Widget Alias".into(),
        alias: "multi-widget".into(),
        steps: vec![
            WorkflowStep { kind: StepType::EchoCmd, target: "/echo calc 10+20".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Speak, target: "step-three".into(), ..Default::default() },
            WorkflowStep { kind: StepType::EchoCmd, target: "/echo weather Львів".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Speak, target: "last-step".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();

    let wf = ws.get_workflow("multi-widget").unwrap();
    let mut run = WorkflowRun::start(wf.clone(), 0, Language::En);
    let ctx = RunContext::default();
    let mut final_res = None;
    loop {
        match run.next_action(10, &ctx) {
            RunStep::Execute { action, step, .. } => match action {
                StepAction::Slash(sl) if step.kind == StepType::EchoCmd => {
                    order.push(step.target.clone());
                    let out = match sl {
                        SlashAction::Weather { .. } => Some(ActionResult::widget(
                            "weather",
                            "weather",
                            serde_json::json!({ "query": "Львів" }),
                            "Weather",
                        )),
                        other => default_slash_action_result(&other),
                    };
                    run.complete_step(StepOutcome::EchoCmd(out));
                }
                StepAction::Speak { phrase } => {
                    order.push(format!("speak:{phrase}"));
                    run.complete_step(StepOutcome::Ok(None));
                }
                _ => {
                    run.complete_step(StepOutcome::Ok(None));
                }
            },
            RunStep::Finished(r) => {
                final_res = Some(workflow_action_result_for_lang("id2", &wf, &r, Language::En));
                break;
            }
            _ => break,
        }
    }
    assert_eq!(order.join(","), "/echo calc 10+20,speak:step-three,/echo weather Львів,speak:last-step");
    let res = final_res.unwrap();
    assert_eq!(res.kind, "widget");
    assert_eq!(res.widget_type, "weather");
    assert_eq!(res.widget_data.unwrap()["query"], "Львів");
}

#[test]
fn ac3_echo_cmd_with_and_without_leading_slash_produce_same_result() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    let variants = [
        ("slash-full", "/echo weather Харків"),
        ("noslash-echo", "echo weather Харків"),
        ("slash-short", "/weather Харків"),
        ("noslash-short", "weather Харків"),
        ("whitespace", "  echo weather Харків  "),
    ];
    for (alias, target) in variants {
        ws.save_workflow(WorkflowAlias {
            id: alias.into(),
            name: alias.into(),
            alias: alias.into(),
            steps: vec![WorkflowStep { kind: StepType::EchoCmd, target: target.into(), ..Default::default() }],
            ..Default::default()
        })
        .unwrap();
    }

    let ctx = RunContext::default();
    let direct_action = run_slash("/echo weather Харків", &ctx).unwrap();
    let mut backend = QaBackend::default();
    let want = backend.run_slash(&direct_action, "/echo weather Харків").unwrap().unwrap();

    for (alias, _) in variants {
        let got = ws
            .execute_action("act", alias, &ctx, &mut backend, WorkflowHooks::default(), None)
            .unwrap();
        assert_eq!(got.kind, "widget");
        assert_eq!(got.widget_type, "weather");
        assert_eq!(got.message, want.message);
        assert_eq!(got.widget_data, want.widget_data);
    }
}

#[test]
fn ac2_ac5_last_echo_text_wins_after_widget_and_trailing_step() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    ws.save_workflow(WorkflowAlias {
        name: "Last text".into(),
        alias: "last-text".into(),
        steps: vec![
            WorkflowStep { kind: StepType::EchoCmd, target: "/echo weather Київ".into(), ..Default::default() },
            WorkflowStep { kind: StepType::EchoCmd, target: "/echo model".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Speak, target: "tail".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();

    let mut backend = QaBackend {
        custom_echo: Some(Box::new(|raw| {
            if raw.contains("model") {
                Ok(Some(ActionResult::text("model", "last echo text")))
            } else {
                Ok(Some(ActionResult::widget("weather", "weather", serde_json::json!({"query": "Київ"}), "")))
            }
        })),
        ..Default::default()
    };

    let res = ws
        .execute_action("a", "last-text", &RunContext::default(), &mut backend, WorkflowHooks::default(), None)
        .unwrap();
    assert_eq!(res.kind, "text");
    assert_eq!(res.message, "last echo text");
    assert!(res.widget_type.is_empty());
}

#[test]
fn ac4_echo_cmd_unknown_command_returns_error() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    ws.save_workflow(WorkflowAlias {
        name: "Broken Echo Step".into(),
        alias: "broken-echo".into(),
        steps: vec![WorkflowStep {
            kind: StepType::EchoCmd,
            target: "/echo unknown_echo_widget_xyz_987".into(),
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();

    let mut backend = QaBackend::default();
    let wf_res = ws.execute("broken-echo", &RunContext::default(), &mut backend, WorkflowHooks::default(), None).unwrap();
    assert!(!wf_res.success);
    assert_eq!(wf_res.steps.len(), 1);
    assert!(!wf_res.steps[0].success);
    assert!(!wf_res.steps[0].message.trim().is_empty());

    let act_res = workflow_action_result_for_lang("id", &ws.get_workflow("broken-echo").unwrap(), &wf_res, Language::En);
    assert_eq!(act_res.kind, "error");
    assert!(!act_res.message.trim().is_empty());
}

#[test]
fn ac5_echo_cmd_text_only_returns_text_in_chat() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    ws.save_workflow(WorkflowAlias {
        name: "Show Model".into(),
        alias: "show-model".into(),
        steps: vec![WorkflowStep { kind: StepType::EchoCmd, target: "/echo model".into(), ..Default::default() }],
        ..Default::default()
    })
    .unwrap();

    let mut backend = QaBackend {
        custom_echo: Some(Box::new(|_| Ok(Some(ActionResult::text("model", "QA text without widget"))))),
        ..Default::default()
    };
    let res = ws
        .execute_action("id", "show-model", &RunContext::default(), &mut backend, WorkflowHooks::default(), None)
        .unwrap();
    assert_eq!(res.kind, "text");
    assert!(res.widget_type.is_empty());
    assert_eq!(res.message, "QA text without widget");
}

#[test]
fn ac6_ac7_ac8_ac9_ac10_command_outcomes_and_hooks() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::Uk);
    for (alias, status, code) in [
        ("ping-local", ExecStatus::Done, 0),
        ("fail-cmd", ExecStatus::Done, 1),
        ("long-ping", ExecStatus::Stopped, 1),
        ("timeout-cmd", ExecStatus::Timeout, 1),
    ] {
        ws.save_workflow(WorkflowAlias {
            name: alias.into(),
            alias: alias.into(),
            steps: vec![WorkflowStep { kind: StepType::Command, target: "ping 127.0.0.1".into(), ..Default::default() }],
            ..Default::default()
        })
        .unwrap();

        let events = std::cell::RefCell::new(Vec::new());
        let mut backend = QaBackend {
            command_handler: Some(Box::new(move |req| {
                Ok(TerminalExecResult {
                    exec_id: req.exec_id.clone(),
                    exit_code: code,
                    duration_ms: 10,
                    success: status == ExecStatus::Done && code == 0,
                    status,
                    output: vec!["line1".into()],
                })
            })),
            ..Default::default()
        };
        let mut on_start = |id: &str, _: &str| events.borrow_mut().push(format!("start:{id}"));
        let mut on_done = |id: &str, r: &TerminalExecResult| {
            events.borrow_mut().push(format!("done:{id}:{:?}", r.status));
        };
        let hooks = WorkflowHooks {
            on_terminal_start: Some(&mut on_start),
            on_terminal_done: Some(&mut on_done),
            ..Default::default()
        };
        let res = ws
            .execute_action("act", alias, &RunContext::default(), &mut backend, hooks, None)
            .unwrap();
        assert!(!res.is_app_launch, "{alias}");
        let events = events.borrow();
        assert_eq!(events.len(), 2);
        assert!(events[0].starts_with("start:"));
        assert!(events[1].starts_with("done:"));
    }
}

#[test]
fn ac11_ac12_sequential_distinct_ids_and_skip_subsequent_on_interrupt() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::Uk);
    ws.save_workflow(WorkflowAlias {
        name: "Mid Cmd".into(),
        alias: "mid-cmd".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Speak, target: "before".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Command, target: "echo middle".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Speak, target: "after".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();

    let mut backend = QaBackend::default();
    let res = ws.execute("mid-cmd", &RunContext::default(), &mut backend, WorkflowHooks::default(), None).unwrap();
    assert!(res.success);
    assert_eq!(backend.inner.spoken, vec!["before", "after"]);

    for (alias, status, keyword) in [
        ("stop-mid", ExecStatus::Stopped, "зупин"),
        ("timeout-mid", ExecStatus::Timeout, "ліміт"),
    ] {
        ws.save_workflow(WorkflowAlias {
            name: alias.into(),
            alias: alias.into(),
            steps: vec![
                WorkflowStep { kind: StepType::Speak, target: "step1".into(), ..Default::default() },
                WorkflowStep { kind: StepType::Command, target: "ping 127.0.0.1".into(), ..Default::default() },
                WorkflowStep { kind: StepType::Speak, target: "step3_must_not_run".into(), ..Default::default() },
            ],
            ..Default::default()
        })
        .unwrap();

        let mut b = QaBackend {
            command_handler: Some(Box::new(move |req| {
                Ok(TerminalExecResult {
                    exec_id: req.exec_id.clone(),
                    exit_code: 1,
                    duration_ms: 5,
                    success: false,
                    status,
                    output: Vec::new(),
                })
            })),
            ..Default::default()
        };
        let wf_res = ws.execute(alias, &RunContext::default(), &mut b, WorkflowHooks::default(), None).unwrap();
        assert!(!wf_res.success);
        assert_eq!(wf_res.steps.len(), 2);
        assert!(wf_res.message.to_lowercase().contains(keyword), "{}", wf_res.message);
        assert_eq!(b.inner.spoken, vec!["step1"]);
    }

    ws.save_workflow(WorkflowAlias {
        name: "Two cmds".into(),
        alias: "two-commands".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Command, target: "echo one".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Command, target: "echo two".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();
    let mut b2 = QaBackend::default();
    let wf_res = ws.execute("two-commands", &RunContext::default(), &mut b2, WorkflowHooks::default(), None).unwrap();
    assert!(wf_res.success);
    assert_eq!(b2.inner.commands.len(), 2);
    assert_ne!(b2.inner.commands[0].exec_id, b2.inner.commands[1].exec_id);
}

#[test]
fn ac13_ac14_window_auto_hide_behavior() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    ws.save_workflow(WorkflowAlias {
        id: "qa-open-work".into(),
        name: "App And URL".into(),
        alias: "open-work".into(),
        steps: vec![
            WorkflowStep { kind: StepType::App, target: "notepad".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Url, target: "https://example.com".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();
    ws.save_workflow(WorkflowAlias {
        id: "qa-widget-alias".into(),
        name: "Widget Alias".into(),
        alias: "widget-alias".into(),
        steps: vec![WorkflowStep { kind: StepType::EchoCmd, target: "/echo calc 1+1".into(), ..Default::default() }],
        ..Default::default()
    })
    .unwrap();
    ws.save_workflow(WorkflowAlias {
        id: "qa-command-alias".into(),
        name: "Command Alias".into(),
        alias: "cmd-alias".into(),
        steps: vec![WorkflowStep { kind: StepType::Command, target: "echo stay_open".into(), ..Default::default() }],
        ..Default::default()
    })
    .unwrap();
    ws.save_workflow(WorkflowAlias {
        id: "qa-mixed-alias".into(),
        name: "Command then URL".into(),
        alias: "mixed-alias".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Command, target: "echo stay_open".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Url, target: "https://example.com".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();

    let mut backend = QaBackend::default();
    for (alias, expected_hide) in [
        ("open-work", true),
        ("widget-alias", false),
        ("cmd-alias", false),
        ("mixed-alias", false),
    ] {
        let res = ws
            .execute_action("id", alias, &RunContext::default(), &mut backend, WorkflowHooks::default(), None)
            .unwrap();
        assert_eq!(res.is_app_launch, expected_hide, "{alias}");
    }
}

#[test]
fn ac15_legacy_workflows_json_loads_executes_and_preserves_format() {
    let tmp = TempDir::new("echo_wf_legacy");
    let working_dir = tmp.path().join("legacy working dir");
    let encoded_dir = serde_json::to_string(&working_dir.to_string_lossy().into_owned()).unwrap();

    let legacy_json = format!(
        r#"[
  {{
    "id": "wf_legacy_100",
    "name": "Legacy Echo Widget",
    "alias": "legacy-weather",
    "description": "Saved before refactoring",
    "steps": [
      {{
        "type": "echo_cmd",
        "target": "/echo weather Київ",
        "delay_ms": 5
      }}
    ],
    "created_at": "2026-01-15T10:00:00Z"
  }},
  {{
    "id": "wf_legacy_101",
    "name": "Legacy Command",
    "alias": "legacy-cmd",
    "steps": [
      {{
        "type": "command",
        "target": "type legacy-marker.txt",
        "working_dir": {encoded_dir}
      }}
    ],
    "created_at": "2026-01-15T10:05:00Z"
  }}
]"#
    );

    let storage_path = workflows_path(tmp.path());
    std::fs::write(&storage_path, &legacy_json).unwrap();

    let mut ws = WorkflowService::in_data_dir(tmp.path()).with_lang(Language::En);
    let loaded = ws.get_workflows();
    assert_eq!(loaded.len(), 2);

    for wf in loaded {
        ws.save_workflow(wf).unwrap();
    }

    let raw_after = std::fs::read_to_string(&storage_path).unwrap();
    let raw_list: Vec<BTreeMap<String, serde_json::Value>> = serde_json::from_str(&raw_after).unwrap();
    for item in raw_list {
        assert!(!item.contains_key("final"));
    }
    let before_val: serde_json::Value = serde_json::from_str(&legacy_json).unwrap();
    let after_val: serde_json::Value = serde_json::from_str(&raw_after).unwrap();
    assert_eq!(before_val, after_val);

    let mut backend = QaBackend::default();
    let act = ws
        .execute_action("id", "legacy-weather", &RunContext::default(), &mut backend, WorkflowHooks::default(), None)
        .unwrap();
    assert_eq!(act.widget_type, "weather");

    let cmd_res = ws
        .execute("legacy-cmd", &RunContext::default(), &mut backend, WorkflowHooks::default(), None)
        .unwrap();
    assert!(cmd_res.success);
    assert_eq!(backend.inner.commands[0].working_dir, working_dir.to_string_lossy());
}

#[test]
fn ac3_legacy_weather_workflow() {
    let mut ws = WorkflowService::in_memory().with_lang(Language::En);
    let ctx = RunContext::default();
    let mut backend = QaBackend::default();
    let mut want: Option<ActionResult> = None;

    for (i, target) in ["/echo weather", "weather", "/weather"].iter().enumerate() {
        let alias = format!("weather-variant-{i}");
        ws.save_workflow(WorkflowAlias {
            id: alias.clone(),
            name: alias.clone(),
            alias: alias.clone(),
            steps: vec![WorkflowStep { kind: StepType::EchoCmd, target: (*target).into(), ..Default::default() }],
            ..Default::default()
        })
        .unwrap();
        let res = ws.execute_action("id", &alias, &ctx, &mut backend, WorkflowHooks::default(), None).unwrap();
        assert_eq!(res.widget_type, "weather", "{target}");
        if let Some(prev) = &want {
            assert_eq!(prev.widget_data, res.widget_data);
            assert_eq!(prev.message, res.message);
        }
        want = Some(res);
    }
}
