//! Shared workflow execution runtime used by widgets, the Aliases panel and the bar.

use std::cell::RefCell;
use std::path::Path;
use std::sync::{
    mpsc::{self, Receiver, RecvTimeoutError},
    Arc, OnceLock,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use echo_core::commands::config::Action as ConfigAction;
use echo_core::i18n::{language, tr, Language};
use echo_core::projects::{ProjectInfo, ProjectLauncher};
use echo_core::settings_store;
use echo_core::slash::{self, AppItem, RunContext};
use echo_core::widgets::WorkflowConfirmPrompt;
use echo_core::workflows::{
    build_progress, skipped_speak_note, workflow_action_result_for_lang, CommandRequest, ExecStatus, SpeakStatus,
    SysAction, TerminalExecResult, WorkflowAlias, WorkflowBackend, WorkflowError, WorkflowHooks, WorkflowProgress,
    WorkflowRunResult, WorkflowRunner, WorkflowService,
};
use echo_platform::exec::{self, AbortHandle, ExecSpec};
use echo_platform::scan::{CatalogScanner, ScanOptions, ALL_SOURCES};
use echo_platform::workstation::{lock_workstation_with, SystemWorkstation, Workstation};
use echo_voice::{
    recorder::RecordingActivity,
    sanitizer::clean_text_for_speech,
    tts::{sink::PlayerSink, voices::VoicePaths, PiperConfig, PiperSynth, Speaker, TtsError, TtsEvent},
};

/// The app's recorder state: nothing is said while a recording runs.
static RECORDING: OnceLock<RecordingActivity> = OnceLock::new();

/// Called once at start-up.
pub fn set_recording_activity(activity: RecordingActivity) {
    let _ = RECORDING.set(activity);
}

pub trait WorkflowTts: Send + Sync {
    /// Returns when the phrase has been said, so the next step starts after it.
    fn speak_step(&self, dir: &Path, phrase: &str, lang: Language, abort: &AbortHandle) -> Result<SpeakStatus, String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemTts;

impl WorkflowTts for SystemTts {
    fn speak_step(&self, dir: &Path, phrase: &str, lang: Language, abort: &AbortHandle) -> Result<SpeakStatus, String> {
        let skip = |reason: &str| Ok(SpeakStatus::Skipped(skipped_speak_note(reason, lang)));
        if std::env::var_os("ECHO_TEST").is_some() {
            return skip(tr("Voice synthesis is not configured"));
        }
        let clean = clean_text_for_speech(phrase);
        let text = if clean.trim().is_empty() { phrase.trim() } else { clean.trim() };
        if text.is_empty() {
            return skip(tr("Empty text"));
        }
        let recording = || RECORDING.get().is_some_and(RecordingActivity::is_active);
        if recording() {
            return skip(tr("Recording in progress"));
        }
        match say(dir, text, &|| abort.is_aborted() || recording()) {
            Ok(()) => Ok(SpeakStatus::Spoken),
            Err(e) => skip(&tts_reason(&e)),
        }
    }
}

/// Says `text` with the configured Piper voice and waits for the end of playback.
fn say(dir: &Path, text: &str, stop: &dyn Fn() -> bool) -> Result<(), TtsError> {
    let s = settings_store::load(dir).0;
    let path_env = std::env::var_os("PATH");
    let paths = VoicePaths {
        data_dir: dir.to_path_buf(),
        voice_dir: &s.voice_dir,
        piper_path: &s.piper_path,
        path_env: path_env.as_deref(),
    };
    let cfg = PiperConfig::new(paths.find_piper()?, paths.find_model(&s.tts_voice)?, s.tts_speed);
    let (tx, rx) = mpsc::channel();
    let speaker = Speaker::new(
        Arc::new(PiperSynth::new(cfg)?),
        PlayerSink::new()?,
        RecordingActivity::default(),
        move |event| {
            // The receiver is gone only when the step has already ended.
            let _ = tx.send(event);
        },
    )?;
    speaker.speak(text)?;
    let mut idle = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(TtsEvent::Started) => {}
            Ok(TtsEvent::Failed(e)) => {
                if e == echo_platform::vc_runtime::message() {
                    return Err(TtsError::RuntimeMissing);
                }
                return Err(TtsError::Playback(e));
            }
            Ok(TtsEvent::Finished | TtsEvent::Stopped) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                // Text without anything to say produces no event: give up after two idle waits.
                if stop() || (idle && !speaker.is_speaking()) {
                    return Ok(());
                }
                idle = !speaker.is_speaking();
            }
        }
    }
}

fn tts_reason(err: &TtsError) -> String {
    match err {
        TtsError::PiperMissing(_) | TtsError::VoiceMissing(_) => tr("Voice synthesis is not configured").to_string(),
        TtsError::Recording => tr("Recording in progress").to_string(),
        _ => err.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExecEvent {
    Progress(WorkflowProgress),
    Confirm(WorkflowConfirmPrompt),
}

pub struct AppWorkflowBackend<'a> {
    pub dir: &'a Path,
    pub lang: Language,
    pub abort: &'a AbortHandle,
    pub apps: &'a [AppItem],
    pub ides: &'a [echo_core::projects::IdeFound],
    pub launcher: ProjectLauncher,
    pub tts: &'a dyn WorkflowTts,
    pub workstation: &'a dyn Workstation,
}

impl WorkflowBackend for AppWorkflowBackend<'_> {
    fn now_ms(&self) -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
    }

    fn is_cancelled(&self) -> bool {
        self.abort.is_aborted()
    }

    fn run_slash(
        &mut self,
        action: &slash::Action,
        raw_cmd: &str,
    ) -> Result<Option<echo_core::workflows::ActionResult>, String> {
        if super::spotlight_worker::perform(action, self.apps, false) {
            Ok(None)
        } else {
            Err(format!("{}: {raw_cmd}", tr("This step cannot run here")))
        }
    }

    fn open_project_path(&mut self, path: &str, ide_or_args: &str) -> Result<(), String> {
        let specific = (!ide_or_args.trim().is_empty()).then_some(ide_or_args);
        let plan = self.launcher.plan_launch(
            ProjectInfo { name: String::new(), path: path.to_string(), ..Default::default() },
            specific,
            self.ides,
            self.apps,
            "",
        );
        let exe = plan.exec_path.as_deref().unwrap_or(&plan.fallback_target);
        let arg = plan.args.first().map_or(String::new(), |a| {
            if a.contains(' ') && !a.starts_with('"') {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        });
        echo_platform::launcher::open(exe, &arg, None, false).map_err(|e| e.to_string())
    }

    fn open_folder(&mut self, path: &str) -> Result<(), String> {
        echo_platform::launcher::open(path, "", None, false).map_err(|e| e.to_string())
    }

    fn speak(&mut self, phrase: &str) -> Result<(), String> {
        self.speak_step(phrase).map(|_| ())
    }

    fn speak_step(&mut self, phrase: &str) -> Result<SpeakStatus, String> {
        self.tts.speak_step(self.dir, phrase, self.lang, self.abort)
    }

    fn run_sys_action(&mut self, action: SysAction) -> Result<(), String> {
        match action {
            SysAction::OpenTaskManager => self.open_folder("taskmgr.exe"),
            SysAction::OpenSettingsUri { uri } => self.open_folder(&uri),
            SysAction::LockWorkstation => lock_workstation_with(self.workstation),
        }
    }

    fn run_command(&mut self, req: &CommandRequest) -> Result<TerminalExecResult, String> {
        let Some(ConfigAction::Exec { plan }) = req.whitelisted.as_ref().map(|v| &v.action) else {
            return Err(tr("This step cannot run here").into());
        };
        let mut output = Vec::new();
        let mut spec = ExecSpec::new(plan.program.clone(), plan.args.clone());
        spec.line_filter = plan.line_filter.clone();
        let done = exec::run(&spec, self.abort, &mut |l| output.push(l.text.clone())).map_err(|e| e.to_string())?;
        Ok(TerminalExecResult {
            exec_id: req.exec_id.clone(),
            exit_code: done.exit_code,
            duration_ms: done.duration.as_millis() as i64,
            success: done.success(),
            status: match done.status {
                exec::ExecStatus::Done => ExecStatus::Done,
                exec::ExecStatus::Stopped => ExecStatus::Stopped,
                exec::ExecStatus::Timeout => ExecStatus::Timeout,
            },
            output,
        })
    }

    fn sleep_ms(&mut self, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if self.abort.is_aborted() {
                return false;
            }
            std::thread::sleep((end - Instant::now()).min(Duration::from_millis(50)));
        }
        !self.abort.is_aborted()
    }
}

pub fn wait_for_confirm(confirm_rx: &Receiver<bool>, abort: &AbortHandle) -> bool {
    loop {
        if abort.is_aborted() {
            return false;
        }
        match confirm_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(approved) => return approved,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

pub fn run_workflow_with(
    dir: &Path,
    wf: &WorkflowAlias,
    abort: &AbortHandle,
    confirm_rx: Option<&Receiver<bool>>,
    tts: &dyn WorkflowTts,
    workstation: &dyn Workstation,
    on_event: &mut dyn FnMut(ExecEvent),
) -> Result<String, String> {
    run_workflow(dir, wf, abort, confirm_rx, tts, workstation, on_event).and_then(format_outcome)
}

fn run_workflow(
    dir: &Path,
    wf: &WorkflowAlias,
    abort: &AbortHandle,
    confirm_rx: Option<&Receiver<bool>>,
    tts: &dyn WorkflowTts,
    workstation: &dyn Workstation,
    on_event: &mut dyn FnMut(ExecEvent),
) -> Result<WorkflowRunResult, String> {
    let mut scan = CatalogScanner::new(ScanOptions::default());
    scan.rescan(&ALL_SOURCES);
    let entries = scan.entries();
    let apps = echo_core::spotlight::apps(&entries);
    let settings = settings_store::load(dir).0;
    let ides = echo_platform::scan::installed_ides();
    let launcher = ProjectLauncher::new(Some(dir), &*settings.project_roots, &*settings.preferred_ide);
    let config = echo_core::commands::user::active().clone();
    let items = WorkflowService::in_data_dir(dir).slash_items();
    let ctx = RunContext { config: Some(&config), apps: &apps, workflows: &items, ..Default::default() };
    let lang = language();
    let mut backend = AppWorkflowBackend { dir, lang, abort, apps: &apps, ides: &ides, launcher, tts, workstation };

    // Both hooks report to the same listener.
    let on_event = RefCell::new(on_event);
    let mut on_step_start = |p: &WorkflowProgress| {
        (on_event.borrow_mut())(ExecEvent::Progress(p.clone()));
    };
    let mut on_confirm =
        |idx: usize, total: usize, step: &echo_core::workflows::WorkflowStep, prompt: &str, is_command: bool| {
            let step_label = build_progress(idx, total, step, lang).step_label;
            (on_event.borrow_mut())(ExecEvent::Confirm(WorkflowConfirmPrompt {
                step: idx + 1,
                total,
                step_label,
                prompt: prompt.to_string(),
                is_command,
            }));
            confirm_rx.is_some_and(|rx| wait_for_confirm(rx, abort))
        };

    let hooks = WorkflowHooks {
        on_step_start: Some(&mut on_step_start),
        on_confirm: Some(&mut on_confirm),
        ..Default::default()
    };
    WorkflowRunner::with_lang(lang).execute(wf, &ctx, &mut backend, hooks, None).map_err(|e| e.to_string())
}

/// A run started from a chat or `/workflow` card; `alias` may also be an id or a name.
pub fn run_alias_by_name(
    dir: &Path,
    alias: &str,
    abort: &AbortHandle,
    confirm_rx: Option<&Receiver<bool>>,
    on_event: &mut dyn FnMut(ExecEvent),
) -> Result<String, String> {
    let Some(wf) = WorkflowService::in_data_dir(dir).get_workflow(alias) else {
        return Err(WorkflowError::NotFound(alias.to_string()).to_string());
    };
    let res = run_workflow(dir, &wf, abort, confirm_rx, &SystemTts, &SystemWorkstation, on_event)?;
    chat_outcome(&wf, &res, language())
}

/// The card shows the reply of the last `/echo` step if there is one, as old Echo's chat did.
fn chat_outcome(wf: &WorkflowAlias, res: &WorkflowRunResult, lang: Language) -> Result<String, String> {
    let out = workflow_action_result_for_lang("widget", wf, res, lang);
    if out.kind == "error" {
        Err(out.message)
    } else if out.message.is_empty() {
        Ok(tr("Done").into())
    } else {
        Ok(out.message)
    }
}

fn format_outcome(res: WorkflowRunResult) -> Result<String, String> {
    if res.success {
        Ok(res.message)
    } else {
        Err(res.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::workflows::{StepType, WorkflowStep};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    struct FakeTts {
        spoken: Mutex<Vec<String>>,
        skip_reason: Option<String>,
    }

    impl WorkflowTts for FakeTts {
        fn speak_step(&self, _: &Path, phrase: &str, lang: Language, _: &AbortHandle) -> Result<SpeakStatus, String> {
            if let Some(reason) = &self.skip_reason {
                return Ok(SpeakStatus::Skipped(skipped_speak_note(reason, lang)));
            }
            self.spoken.lock().unwrap().push(phrase.to_string());
            Ok(SpeakStatus::Spoken)
        }
    }

    struct FakeWorkstation {
        locks: AtomicUsize,
    }

    impl Workstation for FakeWorkstation {
        fn lock(&self) -> Result<(), String> {
            self.locks.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    fn execute_in_memory(
        wf: &WorkflowAlias,
        tts: &dyn WorkflowTts,
        ws: &dyn Workstation,
        approve: bool,
    ) -> Result<String, String> {
        let dir = std::env::temp_dir().join(format!("echo-wf-exec-{}", std::process::id()));
        let abort = AbortHandle::new();
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(approve);
        let mut backend = AppWorkflowBackend {
            dir: &dir,
            lang: Language::En,
            abort: &abort,
            apps: &[],
            ides: &[],
            launcher: ProjectLauncher::new(Some(&dir), "", ""),
            tts,
            workstation: ws,
        };
        let mut events = Vec::new();
        let mut on_step_start = |p: &WorkflowProgress| events.push(p.text.clone());
        let mut on_confirm = |_: usize, _: usize, _: &WorkflowStep, _: &str, _: bool| wait_for_confirm(&rx, &abort);
        let hooks = WorkflowHooks {
            on_step_start: Some(&mut on_step_start),
            on_confirm: Some(&mut on_confirm),
            ..Default::default()
        };
        let ctx = RunContext::default();
        let res = WorkflowRunner::with_lang(Language::En)
            .execute(wf, &ctx, &mut backend, hooks, None)
            .map_err(|e| e.to_string())?;
        assert!(!events.is_empty());
        format_outcome(res)
    }

    #[test]
    fn chat_card_keeps_the_reply_of_an_echo_step() {
        let wf = WorkflowAlias { name: "Calc".into(), alias: "calc".into(), ..Default::default() };
        let mut res = WorkflowRunResult {
            success: true,
            message: "Workflow \"Calc\" completed successfully (1 steps)".into(),
            ..Default::default()
        };
        assert_eq!(chat_outcome(&wf, &res, Language::En), Ok(res.message.clone()));
        res.final_result = Some(echo_core::workflows::ActionResult {
            kind: "text".into(),
            message: "10 + 20 = 30".into(),
            ..Default::default()
        });
        assert_eq!(chat_outcome(&wf, &res, Language::En), Ok("10 + 20 = 30".into()));
    }

    #[test]
    fn confirm_continue_runs_speak_skip_and_fake_lock_without_touching_os() {
        let tts =
            FakeTts { spoken: Mutex::new(Vec::new()), skip_reason: Some("Voice synthesis is not configured".into()) };
        let ws = FakeWorkstation { locks: AtomicUsize::new(0) };
        let wf = WorkflowAlias {
            name: "Nightly".into(),
            alias: "nightly".into(),
            steps: vec![
                WorkflowStep { kind: StepType::Confirm, target: "Lock now?".into(), ..Default::default() },
                WorkflowStep { kind: StepType::Speak, target: "Good night".into(), ..Default::default() },
                WorkflowStep { kind: StepType::SysAction, target: "lock".into(), ..Default::default() },
            ],
            ..Default::default()
        };

        let out = execute_in_memory(&wf, &tts, &ws, true).unwrap();
        assert_eq!(out, "Workflow \"Nightly\" completed successfully (3 steps)");
        assert_eq!(ws.locks.load(Ordering::Relaxed), 1);
        assert!(tts.spoken.lock().unwrap().is_empty());

        let ws_cancel = FakeWorkstation { locks: AtomicUsize::new(0) };
        let err = execute_in_memory(&wf, &tts, &ws_cancel, false).unwrap_err();
        assert_eq!(err, "Workflow \"Nightly\" stopped by user at step 1");
        assert_eq!(ws_cancel.locks.load(Ordering::Relaxed), 0);
    }
}
