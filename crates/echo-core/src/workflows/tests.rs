use super::*;
use crate::chat::timestamp_key;
use crate::commands::CommandsConfig;
use crate::i18n::Language;
use crate::slash::{default_catalog, Action as SlashAction, AppItem, ProjectItem, RunContext};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(super) fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), seq));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
pub(super) struct MockBackend {
    pub now: i64,
    pub cancelled: bool,
    pub spoken: Vec<String>,
    pub folders: Vec<String>,
    pub project_paths: Vec<(String, String)>,
    pub sys_actions: Vec<SysAction>,
    pub slash_calls: Vec<String>,
    pub commands: Vec<CommandRequest>,
    pub sleeps: Vec<u64>,
    pub fail_speak_if_unconfigured: bool,
    pub skip_speak_note: Option<String>,
}

impl WorkflowBackend for MockBackend {
    fn now_ms(&self) -> i64 {
        self.now
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    fn run_slash(&mut self, action: &SlashAction, raw_cmd: &str) -> Result<Option<ActionResult>, String> {
        self.slash_calls.push(raw_cmd.to_string());
        Ok(default_slash_action_result(action))
    }

    fn open_project_path(&mut self, path: &str, ide_or_args: &str) -> Result<(), String> {
        self.project_paths.push((path.to_string(), ide_or_args.to_string()));
        Ok(())
    }

    fn open_folder(&mut self, path: &str) -> Result<(), String> {
        self.folders.push(path.to_string());
        Ok(())
    }

    fn speak(&mut self, phrase: &str) -> Result<(), String> {
        if self.fail_speak_if_unconfigured {
            return Err("voice synthesis is not configured".into());
        }
        self.spoken.push(phrase.to_string());
        Ok(())
    }

    fn speak_step(&mut self, phrase: &str) -> Result<SpeakStatus, String> {
        if let Some(note) = &self.skip_speak_note {
            return Ok(SpeakStatus::Skipped(note.clone()));
        }
        self.speak(phrase).map(|()| SpeakStatus::Spoken)
    }

    fn run_sys_action(&mut self, action: SysAction) -> Result<(), String> {
        self.sys_actions.push(action);
        Ok(())
    }

    fn run_command(&mut self, req: &CommandRequest) -> Result<TerminalExecResult, String> {
        self.commands.push(req.clone());
        Ok(TerminalExecResult {
            exec_id: req.exec_id.clone(),
            exit_code: 0,
            duration_ms: 5,
            success: true,
            status: ExecStatus::Done,
            output: vec!["hello".into()],
        })
    }

    fn sleep_ms(&mut self, ms: u64) -> bool {
        self.sleeps.push(ms);
        self.now += i64::try_from(ms).unwrap_or(0);
        !self.cancelled
    }
}

#[test]
fn workflow_service_crud() {
    let tmp = TempDir::new("echo_wf_crud");
    let mut ws = WorkflowService::in_data_dir(tmp.path()).with_lang(Language::En);
    assert!(ws.get_workflows().is_empty());

    let wf = WorkflowAlias {
        name: "Test Dev".into(),
        alias: "test-dev".into(),
        steps: vec![WorkflowStep {
            kind: StepType::Delay,
            delay_ms: 10,
            ..Default::default()
        }],
        ..Default::default()
    };

    ws.save_workflow(wf).unwrap();
    assert_eq!(ws.get_workflows().len(), 1);

    let mut found = ws.get_workflow("test-dev").expect("workflow found by alias");
    assert_eq!(found.name, "Test Dev");
    assert!(!found.id.is_empty());
    assert!(timestamp_key(&found.created_at).is_some());

    found.description = "Updated description".into();
    ws.save_workflow(found.clone()).unwrap();
    assert_eq!(ws.get_workflows().len(), 1);

    let reloaded = WorkflowService::in_data_dir(tmp.path());
    assert_eq!(reloaded.get_workflows().len(), 1);
    assert_eq!(reloaded.get_workflow("Test Dev").unwrap().description, "Updated description");

    ws.delete_workflow(&found.id).unwrap();
    assert!(ws.get_workflows().is_empty());
    assert_eq!(ws.delete_workflow(""), Err(WorkflowError::EmptyId));
    assert!(matches!(ws.delete_workflow(&found.id), Err(WorkflowError::NotFound(_))));
}

#[test]
fn workflow_service_execution() {
    let tmp = TempDir::new("echo_wf_exec");
    let mut ws = WorkflowService::in_data_dir(tmp.path()).with_lang(Language::En);

    ws.save_workflow(WorkflowAlias {
        name: "Command Runner".into(),
        alias: "runner".into(),
        steps: vec![
            WorkflowStep {
                kind: StepType::Command,
                target: "echo hello".into(),
                delay_ms: 10,
                ..Default::default()
            },
            WorkflowStep {
                kind: StepType::Delay,
                delay_ms: 10,
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .unwrap();

    let ctx = RunContext::default();
    let mut backend = MockBackend::default();
    let mut progress_called = 0usize;
    let res = ws
        .execute(
            "runner",
            &ctx,
            &mut backend,
            WorkflowHooks::default(),
            Some(&mut |_, _, _, _| {
                progress_called += 1;
            }),
        )
        .unwrap();

    assert!(res.success);
    assert_eq!(progress_called, 2);
    assert_eq!(backend.commands.len(), 1);
    assert_eq!(backend.sleeps, vec![10, 10]);

    let missing = ws.execute("non-existent", &ctx, &mut backend, WorkflowHooks::default(), None);
    assert_eq!(missing, Err(WorkflowError::NotFound("non-existent".into())));

    ws.save_workflow(WorkflowAlias {
        name: "Multi Test".into(),
        alias: "multi".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Url, target: "example.com".into(), ..Default::default() },
            WorkflowStep { kind: StepType::App, target: "notepad".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Project, target: "test-proj".into(), ..Default::default() },
        ],
        ..Default::default()
    })
    .unwrap();

    let res_multi = ws.execute("multi", &ctx, &mut backend, WorkflowHooks::default(), None).unwrap();
    assert!(res_multi.success);
    assert_eq!(res_multi.steps.len(), 3);
    assert_eq!(backend.slash_calls, vec!["https://example.com", "notepad"]);
    assert_eq!(backend.project_paths, vec![("test-proj".into(), String::new())]);

    ws.save_workflow(WorkflowAlias {
        name: "Extra Actions".into(),
        alias: "extra".into(),
        steps: vec![
            WorkflowStep {
                kind: StepType::Folder,
                target: tmp.path().to_string_lossy().into_owned(),
                ..Default::default()
            },
            WorkflowStep {
                kind: StepType::Speak,
                target: "Hello from test".into(),
                ..Default::default()
            },
            WorkflowStep {
                kind: StepType::SysAction,
                target: "taskmgr".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .unwrap();

    let res_extra = ws.execute("extra", &ctx, &mut backend, WorkflowHooks::default(), None).unwrap();
    assert!(res_extra.success);
    assert_eq!(backend.spoken, vec!["Hello from test"]);
    assert_eq!(backend.sys_actions, vec![SysAction::OpenTaskManager]);
}

#[test]
fn workflow_action_result_interrupted_keeps_message_with_final() {
    let wf = WorkflowAlias {
        alias: "a".into(),
        name: "a".into(),
        steps: vec![
            WorkflowStep { kind: StepType::EchoCmd, ..Default::default() },
            WorkflowStep { kind: StepType::Command, ..Default::default() },
        ],
        ..Default::default()
    };
    let res = WorkflowRunResult {
        success: false,
        message: "Воркфлоу \"a\" зупинено користувачем на кроці 2".into(),
        steps: vec![
            WorkflowStepResult { success: true, kind: StepType::EchoCmd, ..Default::default() },
            WorkflowStepResult {
                success: false,
                kind: StepType::Command,
                status: Some(ExecStatus::Stopped),
                ..Default::default()
            },
        ],
        final_result: Some(ActionResult::widget("calc", "calculator", serde_json::json!({}), "4")),
        ..Default::default()
    };
    let out = workflow_action_result_for_lang("id", &wf, &res, Language::Uk);
    assert_eq!(out.widget_type, "calculator");
    assert!(out.message.contains("зупинено користувачем"));
    assert!(out.message.contains("пропущено"));
}

#[test]
fn workflow_action_result_success_final_unchanged() {
    let res = WorkflowRunResult {
        success: true,
        message: "ok".into(),
        final_result: Some(ActionResult::text("calc", "4")),
        ..Default::default()
    };
    let out = workflow_action_result_for_lang("id", &WorkflowAlias { alias: "a".into(), ..Default::default() }, &res, Language::En);
    assert_eq!(out.message, "4");
}

#[test]
fn cancelled_run_does_not_start_command() {
    let wf = WorkflowAlias {
        name: "Cancel Test".into(),
        alias: "cancel-test".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Command, target: "echo hi".into(), ..Default::default() },
        ],
        ..Default::default()
    };
    let ctx = RunContext::default();
    let mut backend = MockBackend { cancelled: true, ..Default::default() };
    let runner = WorkflowRunner::with_lang(Language::En);
    let err = runner.execute(&wf, &ctx, &mut backend, WorkflowHooks::default(), None).unwrap_err();
    assert_eq!(err, WorkflowError::Cancelled);
    assert!(backend.commands.is_empty());

    let mut run = WorkflowRun::start(wf, 0, Language::En);
    run.cancel();
    assert_eq!(run.next_action(10, &ctx), RunStep::Cancelled);
}

#[test]
fn workflow_action_result_interrupted_without_final_has_note() {
    for status in [ExecStatus::Stopped, ExecStatus::Timeout] {
        let res = WorkflowRunResult {
            message: "перервано".into(),
            steps: vec![WorkflowStepResult {
                kind: StepType::Command,
                status: Some(status),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = workflow_action_result_for_lang(
            "id",
            &WorkflowAlias { alias: "a".into(), ..Default::default() },
            &res,
            Language::Uk,
        );
        assert_eq!(out.widget_type, "workflow_run");
        assert_eq!(out.workflow_note, "перервано. Наступні кроки пропущено.");
    }
}

#[test]
fn validate_workflow_alias_icon_valid() {
    let base = WorkflowAlias {
        id: "wf_icon_valid".into(),
        name: "Icon Test".into(),
        alias: "icon-test".into(),
        steps: vec![WorkflowStep { kind: StepType::App, target: "notepad.exe".into(), ..Default::default() }],
        ..Default::default()
    };
    let valid_icons = [
        String::new(),
        "rocket".into(),
        "sun".into(),
        "trash".into(),
        "terminal".into(),
        "globe".into(),
        "folder".into(),
        "zap".into(),
        "code".into(),
        "git_branch".into(),
        "custom-icon_123:test".into(),
        "a".repeat(64),
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==".into(),
        "data:image/jpeg;base64,/9j/4AAQSkZJRg==".into(),
        "data:image/webp;base64,UklGRg==".into(),
    ];
    for icon in valid_icons {
        let mut wf = base.clone();
        wf.icon = icon.clone();
        assert!(validate_workflow_alias_for_lang(&wf, &[], &[], Language::En).is_ok(), "{icon:?}");
    }
}

#[test]
fn validate_workflow_alias_icon_invalid() {
    let base = WorkflowAlias {
        id: "wf_icon_invalid".into(),
        name: "Icon Test".into(),
        alias: "icon-test".into(),
        steps: vec![WorkflowStep { kind: StepType::App, target: "notepad.exe".into(), ..Default::default() }],
        ..Default::default()
    };
    let huge = format!("data:image/png;base64,{}", "A".repeat(32 * 1024));
    let invalid_icons = [
        "a".repeat(65),
        "icon name".into(),
        "icon/sub".into(),
        "icon;bad".into(),
        "<svg>".into(),
        "data:text/plain;base64,dGVzdA==".into(),
        "data:image/svg+xml;base64,PHN2Zz4=".into(),
        huge,
        "data:image/png,12345".into(),
        "data:image/png;base64,".into(),
        "https://example.com/icon.png".into(),
    ];
    for icon in invalid_icons {
        let mut wf = base.clone();
        wf.icon = icon.clone();
        let err = validate_workflow_alias_for_lang(&wf, &[], &[], Language::Uk).unwrap_err();
        assert_eq!(err, "Некоректна картинка аліаса", "{icon:?}");
    }
}

#[test]
fn workflow_store_icon_persistence_and_rejection() {
    let tmp = TempDir::new("echo_wf_icon");
    let mut store = WorkflowStore::in_data_dir(tmp.path());

    let err = store
        .save_workflow_for_lang(
            WorkflowAlias {
                name: "Invalid Icon WF".into(),
                alias: "invalid-icon".into(),
                icon: "x".repeat(70),
                steps: vec![WorkflowStep {
                    kind: StepType::App,
                    target: "notepad.exe".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Language::En,
        )
        .unwrap_err();
    assert_eq!(err, WorkflowError::Validation("Invalid alias icon".into()));

    store
        .save_workflow_for_lang(
            WorkflowAlias {
                id: "wf_preset".into(),
                name: "Preset WF".into(),
                alias: "preset-wf".into(),
                icon: "terminal".into(),
                steps: vec![WorkflowStep {
                    kind: StepType::App,
                    target: "cmd.exe".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Language::En,
        )
        .unwrap();

    let data_icon = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    store
        .save_workflow_for_lang(
            WorkflowAlias {
                id: "wf_data".into(),
                name: "Data URL WF".into(),
                alias: "data-wf".into(),
                icon: data_icon.into(),
                steps: vec![WorkflowStep {
                    kind: StepType::App,
                    target: "calc.exe".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Language::En,
        )
        .unwrap();

    assert_eq!(store.get_workflow("wf_preset").unwrap().icon, "terminal");
    assert_eq!(store.get_workflow("wf_data").unwrap().icon, data_icon);
}

#[test]
fn alias_derivation_reserved_and_command_whitelist() {
    let mut store = WorkflowStore::in_memory();
    store.set_reserved_provider(Box::new(default_catalog));

    store
        .save_workflow_for_lang(
            WorkflowAlias {
                name: "Weather".into(),
                steps: vec![WorkflowStep { kind: StepType::Delay, delay_ms: 5, ..Default::default() }],
                ..Default::default()
            },
            Language::En,
        )
        .unwrap();
    assert_eq!(store.get_workflows()[0].alias, "weather-2");

    store
        .save_workflow_for_lang(
            WorkflowAlias {
                id: "тест-юнікод".into(),
                name: "Тест".into(),
                steps: vec![WorkflowStep { kind: StepType::Delay, delay_ms: 5, ..Default::default() }],
                ..Default::default()
            },
            Language::En,
        )
        .unwrap();
    assert_eq!(store.get_workflows()[1].alias, "wf");

    let cfg = CommandsConfig::builtin();
    let apps = [AppItem { slug: "steam".into(), name: "Steam".into(), ..Default::default() }];
    let projects = [ProjectItem { name: "echo_site".into(), path: r"D:\Projects\echo_site".into(), kind: "Rust".into() }];
    let ctx = RunContext {
        config: Some(&cfg),
        apps: &apps,
        projects: &projects,
        ..Default::default()
    };

    let mut backend = MockBackend::default();
    let runner = WorkflowRunner::with_lang(Language::En);
    let wf = WorkflowAlias {
        name: "Safe Cmd".into(),
        alias: "safe-cmd".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Command, target: "ping 127.0.0.1".into(), ..Default::default() },
            WorkflowStep { kind: StepType::App, target: "steam".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Project, target: "echo_site".into(), args: "code".into(), ..Default::default() },
        ],
        ..Default::default()
    };
    let res = runner.execute(&wf, &ctx, &mut backend, WorkflowHooks::default(), None).unwrap();
    assert!(res.success);
    assert!(backend.commands[0].whitelisted.is_some());
    assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(timestamp_key(&format_rfc3339_utc(1_735_689_600_000_000_000)), Some(1_735_689_600_000_000_000));

    let mut unconfigured = MockBackend { fail_speak_if_unconfigured: true, ..Default::default() };
    let bad_wf = WorkflowAlias {
        name: "Bad Steps".into(),
        alias: "bad-steps".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Speak, target: "hi".into(), ..Default::default() },
            WorkflowStep { kind: StepType::SysAction, target: "lock".into(), ..Default::default() },
            WorkflowStep { kind: StepType::SysAction, target: "settings:display".into(), ..Default::default() },
            WorkflowStep { kind: StepType::SysAction, target: "nope".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Command, target: "   ".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Unknown("future_step".into()), ..Default::default() },
        ],
        ..Default::default()
    };
    let bad_res = runner.execute(&bad_wf, &ctx, &mut unconfigured, WorkflowHooks::default(), None).unwrap();
    assert!(!bad_res.success);
    assert_eq!(bad_res.steps.len(), 6);
    assert!(!bad_res.steps[0].success);
    assert!(bad_res.steps[1].success);
    assert!(bad_res.steps[2].success);
    assert!(!bad_res.steps[3].success);
    assert!(!bad_res.steps[4].success);
    assert!(!bad_res.steps[5].success);
    assert_eq!(
        unconfigured.sys_actions,
        vec![SysAction::LockWorkstation, SysAction::OpenSettingsUri { uri: "ms-settings:display".into() }]
    );

    let mut run = WorkflowRun::start(
        WorkflowAlias {
            name: "Delay Cancel".into(),
            alias: "delay-cancel".into(),
            steps: vec![
                WorkflowStep { kind: StepType::Delay, ..Default::default() },
                WorkflowStep { kind: StepType::Speak, target: "never".into(), ..Default::default() },
            ],
            ..Default::default()
        },
        0,
        Language::En,
    );
    assert!(matches!(run.next_action(0, &ctx), RunStep::Immediate { .. }));
    assert_eq!(run.next_action(0, &ctx), RunStep::Wait { step_idx: 0, total: 2, duration_ms: 1000 });
    run.cancel();
    assert_eq!(run.next_action(500, &ctx), RunStep::Cancelled);
}

#[test]
fn confirm_step_pauses_continues_and_cancels_en_and_uk() {
    let wf = WorkflowAlias {
        name: "Deploy".into(),
        alias: "deploy".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Confirm, target: "Deploy to prod?".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Speak, target: "Deployed".into(), ..Default::default() },
        ],
        ..Default::default()
    };
    let ctx = RunContext::default();

    let mut run = WorkflowRun::start(wf.clone(), 0, Language::En);
    let step1 = run.next_action(0, &ctx);
    assert!(matches!(
        &step1,
        RunStep::Confirm { step_idx: 0, total: 2, prompt, is_command: false, .. } if prompt == "Deploy to prod?"
    ));
    // Stays paused until answered.
    assert_eq!(run.next_action(0, &ctx), step1);
    assert!(run.confirm(true));

    let next = run.next_action(10, &ctx);
    assert!(matches!(next, RunStep::Execute { step_idx: 1, total: 2, action: StepAction::Speak { .. }, .. }));
    run.complete_step(StepOutcome::Ok(None));
    let done = run.next_action(20, &ctx);
    let RunStep::Finished(res) = done else { panic!("expected finished result") };
    assert!(res.success);
    assert_eq!(res.steps.len(), 2);
    assert_eq!(res.steps[0].message, "Confirmed");
    assert_eq!(res.message, "Workflow \"Deploy\" completed successfully (2 steps)");

    // Cancel at confirm stops the run with old Echo stopped message.
    let mut cancelled_uk = WorkflowRun::start(wf.clone(), 0, Language::Uk);
    assert!(matches!(cancelled_uk.next_action(0, &ctx), RunStep::Confirm { .. }));
    assert!(cancelled_uk.confirm(false));
    let RunStep::Finished(res_uk) = cancelled_uk.next_action(5, &ctx) else {
        panic!("expected finished on cancel");
    };
    assert!(!res_uk.success);
    assert_eq!(res_uk.steps.len(), 1);
    assert_eq!(res_uk.steps[0].status, Some(ExecStatus::Stopped));
    assert_eq!(res_uk.steps[0].message, "Скасовано користувачем");
    assert_eq!(res_uk.message, "Воркфлоу \"Deploy\" зупинено користувачем на кроці 1");

    // Runner hooks drive confirm step and reject safely when no confirm hook is set.
    let mut backend = MockBackend::default();
    let mut asked = Vec::new();
    let hooks = WorkflowHooks {
        on_confirm: Some(&mut |idx, total, _, prompt, is_cmd| {
            asked.push((idx, total, prompt.to_string(), is_cmd));
            true
        }),
        ..Default::default()
    };
    let ok = WorkflowRunner::with_lang(Language::En).execute(&wf, &ctx, &mut backend, hooks, None).unwrap();
    assert!(ok.success);
    assert_eq!(asked, vec![(0, 2, "Deploy to prod?".into(), false)]);
    assert_eq!(backend.spoken, vec!["Deployed"]);

    let mut no_hook_backend = MockBackend::default();
    let stopped = WorkflowRunner::with_lang(Language::En)
        .execute(&wf, &ctx, &mut no_hook_backend, WorkflowHooks::default(), None)
        .unwrap();
    assert!(!stopped.success);
    assert!(no_hook_backend.spoken.is_empty());
    assert_eq!(stopped.message, "Workflow \"Deploy\" stopped by user at step 1");
}

#[test]
fn requires_confirm_command_pauses_before_executing() {
    let mut cfg = CommandsConfig::builtin();
    cfg.commands.insert(
        "confirm_ping".into(),
        crate::commands::config::CommandDef {
            cmd: "ping 127.0.0.1".into(),
            require_confirm: true,
            ..Default::default()
        },
    );
    let ctx = RunContext { config: Some(&cfg), ..Default::default() };
    let wf = WorkflowAlias {
        name: "Protected Cmd".into(),
        alias: "prot".into(),
        steps: vec![WorkflowStep { kind: StepType::Command, target: "confirm_ping".into(), ..Default::default() }],
        ..Default::default()
    };

    let mut backend = MockBackend::default();
    let mut seen_is_cmd = None;
    let hooks = WorkflowHooks {
        on_confirm: Some(&mut |_, _, _, prompt, is_cmd| {
            seen_is_cmd = Some((prompt.to_string(), is_cmd));
            true
        }),
        ..Default::default()
    };
    let res = WorkflowRunner::with_lang(Language::En).execute(&wf, &ctx, &mut backend, hooks, None).unwrap();
    assert!(res.success);
    assert_eq!(seen_is_cmd, Some(("This command requires your permission before running".into(), true)));
    assert_eq!(backend.commands.len(), 1);

    let mut deny_backend = MockBackend::default();
    let deny_hooks = WorkflowHooks { on_confirm: Some(&mut |_, _, _, _, _| false), ..Default::default() };
    let denied = WorkflowRunner::with_lang(Language::En).execute(&wf, &ctx, &mut deny_backend, deny_hooks, None).unwrap();
    assert!(!denied.success);
    assert!(deny_backend.commands.is_empty());
}

#[test]
fn speak_unconfigured_skips_with_note_and_lock_and_progress_parity() {
    let ctx = RunContext::default();
    let note_en = skipped_speak_note("Voice synthesis is not configured", Language::En);
    let note_uk = skipped_speak_note("Голосовий синтез не налаштовано", Language::Uk);
    assert_eq!(note_en, "Skipped: Voice synthesis is not configured");
    assert_eq!(note_uk, "Пропущено: Голосовий синтез не налаштовано");

    let wf = WorkflowAlias {
        name: "Evening".into(),
        alias: "evening".into(),
        steps: vec![
            WorkflowStep { kind: StepType::Speak, target: "Good night".into(), ..Default::default() },
            WorkflowStep { kind: StepType::SysAction, target: "блокування".into(), ..Default::default() },
            WorkflowStep { kind: StepType::Delay, delay_ms: 5, ..Default::default() },
        ],
        ..Default::default()
    };

    let mut backend = MockBackend { skip_speak_note: Some(note_en.clone()), ..Default::default() };
    let mut started = Vec::new();
    let hooks = WorkflowHooks {
        on_step_start: Some(&mut |p| started.push(p.text.clone())),
        ..Default::default()
    };
    let res = WorkflowRunner::with_lang(Language::En).execute(&wf, &ctx, &mut backend, hooks, None).unwrap();
    assert!(res.success);
    assert!(backend.spoken.is_empty());
    assert!(res.steps[0].success);
    assert_eq!(res.steps[0].message, "Skipped: Voice synthesis is not configured");
    assert_eq!(backend.sys_actions, vec![SysAction::LockWorkstation]);
    assert_eq!(res.steps[1].message, "Computer locked");
    assert_eq!(
        started,
        vec![
            "Step 1 of 3: Good night",
            "Step 2 of 3: блокування",
            "Step 3 of 3: Delay",
        ]
    );
    assert_eq!(res.message, "Workflow \"Evening\" completed successfully (3 steps)");

    let mut uk_backend = MockBackend { skip_speak_note: Some(note_uk), ..Default::default() };
    let mut started_uk = Vec::new();
    let hooks_uk = WorkflowHooks {
        on_step_start: Some(&mut |p| started_uk.push(p.text.clone())),
        ..Default::default()
    };
    let res_uk = WorkflowRunner::with_lang(Language::Uk).execute(&wf, &ctx, &mut uk_backend, hooks_uk, None).unwrap();
    assert!(res_uk.success);
    assert_eq!(started_uk[0], "Крок 1 з 3: Good night");
    assert_eq!(res_uk.steps[1].message, "Комп'ютер заблоковано");
    assert_eq!(confirm_labels_for_lang(false, Language::Uk), ("Потрібне підтвердження дії", "Продовжити", "Скасувати"));
    assert_eq!(confirm_labels_for_lang(true, Language::Uk), ("Потрібне підтвердження дії", "Виконати (Enter)", "Скасувати (Esc)"));
    assert_eq!(confirm_labels_for_lang(true, Language::En), ("Confirmation required", "Run (Enter)", "Cancel (Esc)"));
}
