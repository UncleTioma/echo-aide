//! One chat turn through the brain router: primary provider, fallback, local model, privacy
//! masking and commands. Runs on its own threads and reports events to the UI loop.
//! The pill and voice mode build their provider chain here too (`chain`).

use super::documents;
use super::provider::{self, Factory};
use crate::shell::{
    pill_brain::{Sink, Tap},
    privacy::{Denied, Masker},
    recording_qa::{self, RecordingChat},
    slash_exec,
};
use echo_brain::{
    http::CancelToken,
    providers::{Provider, ProviderError},
    router::{
        fallback::FallbackClient, provider_client::ProviderClient, ActionResult, BrainResponse, BrainRouter,
        CoreCommandDispatcher, CoreSlashExecutor, LlmClient, RawAttachment, RouteKind,
    },
};
use echo_core::{
    catalog::CatalogEntry,
    chat::{
        stream::{request_turns, Coalescer, Turn, Update},
        window::{mime_for, MAX_ATTACHMENT_BYTES},
        ChatMessage, FileAttachment,
    },
    commands::{timer_parse::LocalClock, user},
    i18n::{self, tr, tr_args},
    privacy::{cloud_provider, MaskedResult},
    projects::AliasStore,
    provider_chain,
    resolve::{Catalog, CatalogApp, CatalogFlow},
    settings::Settings,
    slash::{self, AppItem, ProjectItem, RunContext, WorkflowItem},
    widgets::Widget,
};
use echo_platform::uiloop::{self, Event as UiEvent};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

/// Installed apps, read on the worker.
pub type Apps = Arc<dyn Fn() -> Vec<AppItem> + Send + Sync>;
/// Indexed projects, read on the worker.
pub type Projects = Arc<dyn Fn() -> Vec<ProjectItem> + Send + Sync>;

/// The turns a provider gets for `history`: the model reads what a widget showed, not its
/// stored state. The pill and voice use it too.
pub fn turns(history: &[ChatMessage], provider: &str, limit: i32, continuing: bool) -> Vec<Turn> {
    let now = crate::shell::widgets::now_ms();
    let readable: Vec<ChatMessage> = history
        .iter()
        .map(|m| {
            let mut m = m.clone();
            if let Some(w) = (m.kind == "widget").then(|| serde_json::from_str::<Widget>(&m.content).ok()).flatten() {
                m.content = w.summary(now);
            }
            m
        })
        .collect();
    request_turns(&readable, provider, limit, continuing)
}

pub fn turn_messages(turns: &[Turn]) -> Vec<ChatMessage> {
    turns
        .iter()
        .map(|t| ChatMessage {
            role: if t.assistant { "assistant" } else { "user" }.into(),
            content: t.text.clone(),
            kind: "text".into(),
            ..Default::default()
        })
        .collect()
}

/// The full machine catalog, scanned once on demand.
pub fn system_catalog() -> &'static [CatalogEntry] {
    static CATALOG: OnceLock<Vec<CatalogEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        use echo_platform::scan::{CatalogScanner, ScanOptions, ALL_SOURCES};
        let mut scan = CatalogScanner::new(ScanOptions::default());
        scan.rescan(&ALL_SOURCES);
        scan.entries()
    })
}

/// The apps of this machine, scanned once, when the first message is sent.
pub fn system_apps() -> Apps {
    Arc::new(|| slash_exec::split_catalog(system_catalog()).0)
}

/// The projects of this machine, scanned once on demand.
pub fn system_projects() -> Projects {
    Arc::new(|| slash_exec::split_catalog(system_catalog()).1)
}

pub struct Job {
    pub generation: u64,
    pub provider: String,
    pub settings: Settings,
    pub turns: Vec<Turn>,
    /// Files of the message being answered.
    pub attachments: Vec<FileAttachment>,
    /// The last turn asks to go on with a cut-off answer.
    pub continuing: bool,
    /// Set when the chat is about a recording.
    pub recording: Option<RecordingChat>,
    pub dir: PathBuf,
    pub apps: Apps,
    pub projects: Projects,
}

pub enum Event {
    Update(Update),
    /// The answer is an action; nothing has been carried out yet.
    Action(Box<slash::Action>),
}

/// What the provider chain tells whoever is streaming the answer.
pub(crate) enum Step {
    /// A provider is about to be asked: drop what an earlier one streamed.
    Attempt(Option<MaskedResult>),
    Delta(String),
    End(Result<Answer, String>),
}

pub(crate) struct Answer {
    outcome: Outcome,
    by: String,
    notice: String,
}

pub(crate) enum Outcome {
    Text(String),
    Run(Box<slash::Action>, String),
}

/// What happened on the way to an answer.
#[derive(Default)]
pub(crate) struct Trail {
    pub(crate) answered_by: String,
    pub(crate) failure: String,
    pub(crate) warning: String,
    /// The user refused to send: no other provider's answer counts either.
    pub(crate) denied: bool,
}

pub(crate) type Steps = Arc<dyn Fn(Step) + Send + Sync>;

/// One provider of the chain: masks what leaves the machine and notes who answered.
struct Link {
    inner: ProviderClient,
    name: String,
    /// Set when this provider is in the cloud and anonymization is on.
    mask: Option<Arc<Masker>>,
    /// The turn carries a document whose text is in the prompt.
    documents: bool,
    steps: Steps,
    trail: Arc<Mutex<Trail>>,
}

impl Link {
    fn ask(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        attachments: &[RawAttachment],
        hints: &[String],
        lang: i18n::Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        let Some(masker) = &self.mask else {
            (self.steps)(Step::Attempt(None));
            return self.inner.generate_with_attachments(history, prompt, attachments, hints, lang, cancel);
        };
        if self.documents || !attachments.is_empty() {
            let reason = tr("Anonymization is on: images and documents cannot be sent to a cloud model.");
            return Err(ProviderError::Unavailable(reason.into()));
        }
        let masked = masker.request(history, prompt, cancel).map_err(|e| {
            if e != Denied::Cancelled {
                return ProviderError::Unavailable(e.message());
            }
            if let Ok(mut trail) = self.trail.lock() {
                (trail.failure, trail.denied) = (e.message(), true);
            }
            ProviderError::Cancelled
        })?;
        let (sent, prompt, map) = (masked.history, masked.prompt, masked.map);
        if let Ok(mut trail) = self.trail.lock() {
            trail.warning = map.warning.clone();
        }
        (self.steps)(Step::Attempt(Some(map.clone())));
        let mut response = self.inner.generate_with_attachments(&sent, &prompt, &[], hints, lang, cancel)?;
        masker.note_answer();
        response.text_response = map.restore(&response.text_response);
        restore_values(&mut response.arguments, &map);
        Ok(response)
    }
}

fn restore_values(value: &mut Value, map: &MaskedResult) {
    match value {
        Value::String(s) => *s = map.restore(s),
        Value::Array(items) => items.iter_mut().for_each(|v| restore_values(v, map)),
        Value::Object(items) => items.values_mut().for_each(|v| restore_values(v, map)),
        _ => {}
    }
}

impl LlmClient for Link {
    fn generate(
        &self,
        prompt: &str,
        hints: &[String],
        lang: i18n::Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        self.generate_with_attachments(&[], prompt, &[], hints, lang, cancel)
    }

    fn generate_with_history(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        hints: &[String],
        lang: i18n::Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        self.generate_with_attachments(history, prompt, &[], hints, lang, cancel)
    }

    fn generate_with_attachments(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        attachments: &[RawAttachment],
        hints: &[String],
        lang: i18n::Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        let result = self.ask(history, prompt, attachments, hints, lang, cancel);
        if let Ok(mut trail) = self.trail.lock() {
            match &result {
                Ok(_) => trail.answered_by = self.name.clone(),
                Err(e) if trail.failure.is_empty() => {
                    trail.failure = provider::failure(&self.name, &e.to_string());
                }
                Err(_) => {}
            }
        }
        result
    }

    fn generate_title(
        &self,
        prompt: &str,
        lang: i18n::Language,
        cancel: &CancelToken,
    ) -> Result<String, ProviderError> {
        let Some(masker) = &self.mask else {
            return self.inner.generate_title(prompt, lang, cancel);
        };
        let masked = masker.known(prompt).map_err(|e| ProviderError::Unavailable(e.message()))?;
        Ok(masked.restore(&self.inner.generate_title(&masked.text, lang, cancel)?))
    }
}

/// Primary, then the configured fallback, then the local model.
#[allow(clippy::too_many_arguments)]
pub(crate) fn chain(
    factory: &Factory,
    s: &Settings,
    primary: &str,
    steps: &Steps,
    trail: &Arc<Mutex<Trail>>,
    documents: bool,
    commands: bool,
    masker: &Arc<Masker>,
) -> Result<Arc<dyn LlmClient>, String> {
    let link = |name: &str, inner: Arc<dyn Provider>| -> Arc<dyn LlmClient> {
        let sent = steps.clone();
        let sink: Sink = Arc::new(move |delta: &str| {
            sent(Step::Delta(delta.to_string()));
        });
        let tap: Arc<dyn Provider> = Arc::new(Tap { inner, sink });
        let client = if name == "local" {
            ProviderClient::local_builtin(Arc::new(move || tap.clone()))
        } else {
            ProviderClient::new(tap, provider::model_of(s, name)).with_history_limit(s.chat_history_limit)
        };
        Arc::new(Link {
            inner: if commands && name != "claude_code" {
                client.with_commands(user::active().clone())
            } else {
                client
            },
            name: name.to_string(),
            mask: (s.privacy_anonymize && cloud_provider(name)).then(|| masker.clone()),
            documents,
            steps: steps.clone(),
            trail: trail.clone(),
        })
    };

    let names = provider_chain::names(primary, &s.fallback_provider, s.enable_offline_fallback);
    let mut missing = String::new();
    let mut client: Option<Arc<dyn LlmClient>> = None;
    for name in names.iter().rev() {
        match factory(name, s) {
            Ok(inner) => {
                let this = link(name, inner);
                client = Some(match client {
                    Some(next) => Arc::new(FallbackClient::new(Some(this), Some(next), *name, "", None, None)),
                    None => this,
                });
            }
            Err(e) if *name == primary => missing = e,
            Err(_) => {}
        }
    }
    if let (false, Ok(mut trail)) = (missing.is_empty(), trail.lock()) {
        trail.failure = format!("{}: {missing}", provider::label(primary));
    }
    client.ok_or(missing)
}

/// The chat's provider chain (fallback, masking) without commands or tools, for one-shot
/// tasks such as recording summaries.
pub fn one_shot_client(
    factory: &Factory,
    settings: &Settings,
    masker: &Arc<Masker>,
) -> Result<Arc<dyn LlmClient>, String> {
    // Nothing streams: steps are dropped.
    let steps: Steps = Arc::new(|_| {});
    let trail = Arc::new(Mutex::new(Trail::default()));
    chain(factory, settings, &settings.ai_provider, &steps, &trail, false, false, masker)
}

/// Text files travel inside the prompt, everything else as an attachment.
fn files(job: &Job, prompt: &mut String) -> Result<Vec<RawAttachment>, String> {
    let mut parts = Vec::new();
    for file in &job.attachments {
        let size = std::fs::metadata(&file.path).map_err(|e| format!("{}: {e}", file.name))?.len();
        if size > MAX_ATTACHMENT_BYTES {
            return Err(format!("{}: {}", file.name, tr("The file is too large.")));
        }
        let data = std::fs::read(&file.path).map_err(|e| format!("{}: {e}", file.name))?;
        let mime = mime_for(&file.name);
        if documents::is_document(&file.name) {
            let text = documents::prompt_text(&file.name, &data)?;
            prompt.push_str(&format!("\n\n--- {} ---\n{text}", file.name));
        } else if mime == "text/plain" {
            prompt.push_str(&format!("\n\n--- {} ---\n{}", file.name, echo_docs::decode_text(&data)));
        } else {
            parts.push(RawAttachment { name: file.name.clone(), mime_type: mime.into(), data, path: String::new() });
        }
    }
    Ok(parts)
}

struct Commands {
    apps: Vec<AppItem>,
    projects: Vec<ProjectItem>,
    workflows: Vec<WorkflowItem>,
}

impl Commands {
    /// What the router decided to do, ready for the window.
    fn outcome(&self, result: ActionResult) -> Result<Outcome, String> {
        let config = user::active().clone();
        let ctx = RunContext {
            config: Some(&config),
            apps: &self.apps,
            projects: &self.projects,
            workflows: &self.workflows,
            clock: clock(),
        };
        let Some(action) = slash_exec::action_from_result(&result, &ctx)? else {
            return Ok(Outcome::Text(result.message));
        };
        let action = match action {
            slash::Action::LaunchApp { slug, args } => {
                let app = self
                    .apps
                    .iter()
                    .find(|a| a.slug == slug)
                    .ok_or_else(|| tr_args("App not found: {slug}", &[("slug", &slug)]))?;
                slash::Action::LaunchTarget { target: app.exec_path.clone(), args }
            }
            // Still `/ask` here: it had no question.
            slash::Action::AskAi { .. } => return Err(tr("Usage: /ask <question>").into()),
            slash::Action::Unknown { input } => {
                return Err(tr_args("Unknown command: {input}", &[("input", &input)]));
            }
            slash::Action::Empty => return Ok(Outcome::Text(result.message)),
            other => other,
        };
        Ok(Outcome::Run(Box::new(action), result.message))
    }
}

fn clock() -> LocalClock {
    let (h, m, s, _) = uiloop::local_time();
    LocalClock {
        unix_ms: crate::shell::widgets::now_ms(),
        ms_of_day: u32::from(h) * 3_600_000 + u32::from(m) * 60_000 + u32::from(s) * 1000,
    }
}

fn route(factory: &Factory, job: &Job, steps: &Sender<Step>, cancel: &CancelToken) -> Result<Answer, String> {
    let mut aliases = AliasStore::in_data_dir(&job.dir);
    aliases.load();
    let commands = Commands {
        apps: (job.apps)(),
        projects: (job.projects)(),
        workflows: slash_exec::all_workflows(&job.dir, &aliases),
    };
    let trail = Arc::new(Mutex::new(Trail::default()));
    let to_pump = steps.clone();
    let sink: Steps = Arc::new(move |step| {
        let _ = to_pump.send(step);
    });
    // A question about a recording goes to the model with the transcript, not to the router.
    if let Some(recording) = job.recording.as_ref().filter(|_| job.attachments.is_empty()) {
        let question = job.turns.last().map_or("", |t| t.text.as_str());
        if !recording_qa::is_command(question, false) {
            let ask = recording_qa::Ask {
                factory,
                settings: &job.settings,
                provider: &job.provider,
                data_dir: &job.dir,
                chat: recording,
                question,
                steps: &sink,
                trail: &trail,
                cancel,
            };
            let text = recording_qa::answer(&ask)?;
            return answered(Outcome::Text(text), &job.provider, &trail);
        }
    }
    let has_docs = job.attachments.iter().any(|f| documents::is_document(&f.name));
    let id = job.recording.as_ref().map(|r| r.id.as_str());
    let masker = Masker::for_chat(&job.settings, &job.dir, id);
    let llm = chain(factory, &job.settings, &job.provider, &sink, &trail, has_docs, true, &masker);
    let missing = llm.as_ref().err().cloned();
    let router =
        BrainRouter::new(llm.ok(), Some(Arc::new(CoreCommandDispatcher::new(user::active().clone(), None))), None);
    let lang = i18n::language();
    router.set_lang_getter(Arc::new(move || lang));
    router.set_slash_runner(Arc::new(CoreSlashExecutor {
        apps: commands.apps.clone(),
        projects: commands.projects.clone(),
        workflows: commands.workflows.clone(),
        clock: clock(),
        ..CoreSlashExecutor::default()
    }));
    let catalog = Catalog::new(
        1,
        commands
            .apps
            .iter()
            .map(|a| CatalogApp { slug: a.slug.clone(), name: a.name.clone(), aliases: a.aliases.clone() })
            .collect(),
        commands.workflows.iter().map(|w| CatalogFlow { alias: w.alias.clone(), name: w.name.clone() }).collect(),
    )
    // For "open device manager"; not part of the apps the model is told about.
    .with_tools(echo_core::system_tools::available());
    router.set_catalog(Arc::new(move || Some(catalog.clone())));

    let mut history = turn_messages(&job.turns);
    let mut prompt = history.pop().map(|m| m.content).unwrap_or_default();
    let attachments = files(job, &mut prompt)?;
    // Files and "continue" go straight to the model: their words are not commands.
    let result = if job.continuing || !job.attachments.is_empty() {
        router.process_document_input_with_history(&history, &prompt, &attachments, cancel)
    } else {
        router.process_input_with_history(&history, &prompt, false, cancel)
    };
    // `/ask <question>` is routed once more, as the question itself.
    let question = match &result {
        Ok(r) => match r.action.as_ref().and_then(|a| a.slash_action.as_ref()) {
            Some(slash::Action::AskAi { prompt }) => Some(prompt.trim().to_string()),
            _ => None,
        },
        Err(_) => None,
    };
    let result = match question.filter(|q| !q.is_empty()) {
        Some(q) => router.process_input_with_history(&history, &q, false, cancel),
        None => result,
    };
    if trail.lock().is_ok_and(|t| t.denied) {
        return Err(tr("Sending cancelled").to_string());
    }
    let result = match result {
        Ok(result) => result,
        Err(e) => {
            let failure = trail.lock().map(|t| t.failure.clone()).unwrap_or_default();
            return Err(if failure.is_empty() { e.to_string() } else { failure });
        }
    };
    let outcome = match result.kind {
        RouteKind::Text => Outcome::Text(result.text),
        RouteKind::Error => return Err(missing.filter(|m| !m.is_empty()).unwrap_or(result.text)),
        RouteKind::Action => commands.outcome(result.action.unwrap_or_default())?,
    };
    answered(outcome, &job.provider, &trail)
}

/// The answer with its notes about a fallback and the anonymizer.
fn answered(outcome: Outcome, provider: &str, trail: &Mutex<Trail>) -> Result<Answer, String> {
    let trail = trail.lock().map_err(|_| "chat worker failed".to_string())?;
    let mut notes = Vec::new();
    if !trail.answered_by.is_empty() && trail.answered_by != provider {
        notes.push(format!("{} {}", tr("Fallback answer."), trail.failure));
    }
    if !trail.warning.is_empty() {
        notes.push(trail.warning.clone());
    }
    Ok(Answer { outcome, by: trail.answered_by.clone(), notice: notes.join(" · ") })
}

/// The answer so far as the user should read it.
pub(crate) fn shown(raw: &str, map: Option<&MaskedResult>) -> String {
    let Some(map) = map else { return raw.to_string() };
    // Hold back a placeholder that has not fully arrived.
    let whole = match raw.rfind('[') {
        Some(at) if !raw[at..].contains(']') && raw.len() - at < 32 => &raw[..at],
        _ => raw,
    };
    map.restore(whole)
}

/// Streams `job`; events arrive coalesced and wake the UI loop.
pub fn start(factory: Factory, job: Job, cancel: CancelToken) -> Receiver<(u64, Event)> {
    let (tx, rx) = mpsc::channel();
    let generation = job.generation;
    let send = move |event: Event| {
        let ok = tx.send((generation, event)).is_ok();
        uiloop::post(UiEvent::WorkerReady);
        ok
    };
    let (steps, inbox) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("echo-chat-stream".into())
        .spawn({
            let send = send.clone();
            let cancel = cancel.clone();
            move || pump(&inbox, &cancel, &send)
        })
        .and_then(|_| {
            std::thread::Builder::new().name("echo-chat-route".into()).spawn(move || {
                let answer = route(&factory, &job, &steps, &cancel);
                let _ = steps.send(Step::End(answer));
            })
        });
    if let Err(e) = spawned {
        send(Event::Update(Update::Failed(e.to_string())));
    }
    rx
}

fn pump(inbox: &Receiver<Step>, cancel: &CancelToken, send: &dyn Fn(Event) -> bool) {
    let update = |u: Update| send(Event::Update(u));
    let started = Instant::now();
    let mut pending = Coalescer::default();
    // What the current provider streamed, and what of it was sent on.
    let (mut raw, mut sent, mut map) = (String::new(), String::new(), None);
    loop {
        let wait = pending.wait(started.elapsed()).unwrap_or(Duration::from_millis(200));
        let step = match inbox.recv_timeout(wait) {
            Ok(step) => Some(step),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                Some(Step::End(Err(tr("The connection closed before the answer ended.").into())))
            }
        };
        if cancel.is_cancelled() {
            return;
        }
        match step {
            Some(Step::Attempt(next)) => {
                map = next;
                raw.clear();
                pending.take_all();
                if !sent.is_empty() {
                    sent.clear();
                    update(Update::Replace(String::new()));
                }
            }
            Some(Step::Delta(delta)) => {
                raw.push_str(&delta);
                pending.push(&delta);
            }
            Some(Step::End(answer)) => {
                match answer {
                    Ok(Answer { outcome, by, notice }) => {
                        let text = match outcome {
                            Outcome::Text(text) => text,
                            Outcome::Run(action, message) => {
                                send(Event::Action(action));
                                if message.is_empty() {
                                    tr("Done").to_string()
                                } else {
                                    message
                                }
                            }
                        };
                        if text != sent {
                            update(Update::Replace(text));
                        }
                        update(Update::Answered { by, notice });
                        update(Update::Done);
                    }
                    Err(error) => {
                        // What did arrive stays in the chat.
                        let text = shown(&raw, map.as_ref());
                        if text != sent {
                            update(Update::Replace(text));
                        }
                        update(Update::Failed(error));
                    }
                }
                return;
            }
            None => {}
        }
        if pending.take_due(started.elapsed()).is_some() {
            let text = shown(&raw, map.as_ref());
            if text != sent {
                sent = text.clone();
                if !update(Update::Replace(text)) {
                    return;
                }
            }
        }
    }
}
