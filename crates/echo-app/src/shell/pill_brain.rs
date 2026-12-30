//! The pill's blocking side: catalog and aliases for suggestions, and queries through the router.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use echo_brain::{
    http::CancelToken,
    providers::{collect, ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError, Response},
    router::{BrainRouter, CoreCommandDispatcher, CoreSlashExecutor, RouteKind},
    stream::StreamEvent,
};
use echo_core::{
    catalog::CatalogEntry,
    chat::{heuristic_title, ChatMessage, ChatStore},
    i18n::{self, tr, tr_args, Language},
    projects::{AliasStore, UserAlias},
    resolve::{Catalog, CatalogApp, CatalogFlow},
    settings::Settings,
    settings_store,
    slash::{self, AppItem, ProjectItem, RecordAction, RunContext, Surface, WorkflowItem},
    spotlight::Intent,
    widgets::{Effect, Widget},
};
use echo_platform::{
    scan::{CatalogScanner, ScanOptions, ALL_SOURCES},
    uiloop::{self, Event},
};

use super::{
    chat::{
        brain::{self, Step, Steps, Trail},
        provider::{self, Factory},
        storage::DiskStorage,
    },
    privacy::{recording_of, Masker},
    recording_qa::{self, RecordingChat},
    slash_exec::{self, ActionExec},
    spotlight_worker::{self, Operation},
};

/// Where the streamed text of one answer goes.
pub(super) type Sink = Arc<dyn Fn(&str) + Send + Sync>;

/// The answer as it arrives.
#[derive(Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// What the current provider showed is void (restored private data changed it).
    Restart,
    /// The answer broke off and this provider takes over; what was shown stays.
    Switched(String),
}

pub type Pieces = Arc<dyn Fn(Piece) + Send + Sync>;

/// Turns the chain's steps into pieces with private data restored.
fn restored(out: Pieces, interrupted: Arc<AtomicBool>) -> Steps {
    // What the provider streamed, what of it was shown, and its placeholder map.
    let state = Mutex::new((String::new(), String::new(), None));
    Arc::new(move |step| {
        let Ok(mut state) = state.lock() else { return };
        let (raw, sent, map) = &mut *state;
        match step {
            Step::Attempt(next) => {
                *map = next;
                raw.clear();
                if !sent.is_empty() {
                    sent.clear();
                    interrupted.store(true, Ordering::Release);
                }
            }
            Step::Delta(delta) => {
                raw.push_str(&delta);
                let text = brain::shown(raw, map.as_ref());
                match text.strip_prefix(sent.as_str()) {
                    Some("") => {}
                    Some(more) => out(Piece::Text(more.to_string())),
                    None => {
                        out(Piece::Restart);
                        out(Piece::Text(text.clone()));
                    }
                }
                *sent = text;
            }
            Step::End(_) => {}
        }
    })
}

/// A provider of the chain that says so when it takes over a broken answer.
struct Named {
    inner: Arc<dyn Provider>,
    label: String,
    interrupted: Arc<AtomicBool>,
    out: Pieces,
}

impl Provider for Named {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        if self.interrupted.load(Ordering::Acquire) {
            (self.out)(Piece::Switched(self.label.clone()));
        }
        self.inner.stream(req, cancel)
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.inner.list_models()
    }
}

fn named(factory: Factory, interrupted: Arc<AtomicBool>, out: Pieces) -> Factory {
    Arc::new(move |name, settings| {
        Ok(Arc::new(Named {
            inner: factory(name, settings)?,
            label: provider::label(name).to_string(),
            interrupted: interrupted.clone(),
            out: out.clone(),
        }) as Arc<dyn Provider>)
    })
}

/// Text that may turn out to be a command reply for the router, not an answer.
fn could_be_command(text: &str) -> bool {
    let t = text.trim_start();
    t.is_empty() || t.starts_with('{') || t.starts_with("```") || "```".starts_with(t)
}

/// The router asks for whole answers; this passes the deltas on while collecting them.
pub(super) struct Tap {
    pub(super) inner: Arc<dyn Provider>,
    pub(super) sink: Sink,
}

impl Provider for Tap {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        self.inner.stream(req, cancel)
    }

    fn complete(&self, req: &ChatRequest, cancel: CancelToken) -> Result<Response, ProviderError> {
        let (tx, rx) = mpsc::channel();
        let (mut seen, mut sent) = (String::new(), 0);
        for event in self.inner.stream(req, cancel) {
            if let StreamEvent::Delta(delta) = &event {
                seen.push_str(delta);
                if !could_be_command(&seen) {
                    (self.sink)(&seen[sent..]);
                    sent = seen.len();
                }
            }
            let last = event.is_terminal();
            let _ = tx.send(event);
            if last {
                break;
            }
        }
        drop(tx);
        collect(&rx)
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.inner.list_models()
    }
}

/// What a query led to. Nothing has been launched yet.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Text(String),
    Run(slash::Action),
    HandOffChat(String),
    Failed(String),
}

pub struct Query<'a> {
    pub text: &'a str,
    /// Spoken, not typed: the router may read it more loosely.
    pub voice: bool,
    pub settings: &'a Settings,
    /// Builds the providers of the chain.
    pub factory: &'a Factory,
    pub apps: &'a [AppItem],
    pub projects: &'a [ProjectItem],
    pub workflows: &'a [WorkflowItem],
    pub history: &'a [ChatMessage],
}

/// The earlier messages as the chat would send them: widgets by what they showed, the same
/// trimming. Privacy masking happens later, in the provider chain, as for the chat.
fn model_history(history: &[ChatMessage], settings: &Settings) -> Vec<ChatMessage> {
    let turns = brain::turns(history, &settings.ai_provider, settings.chat_history_limit, false);
    brain::turn_messages(&turns)
}

fn ask_prefix(trimmed: &str) -> Option<&str> {
    let head = trimmed.get(..4)?;
    if !head.eq_ignore_ascii_case("/ask") {
        return None;
    }
    match trimmed.get(4..) {
        Some("") => Some(""),
        Some(rest) if rest.starts_with(char::is_whitespace) => Some(rest.trim()),
        _ => None,
    }
}

fn is_conversational(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.starts_with('/') || ask_prefix(trimmed).is_some()
}

fn prompt_for_history(text: &str) -> &str {
    let trimmed = text.trim();
    ask_prefix(trimmed).filter(|p| !p.is_empty()).unwrap_or(trimmed)
}

#[cfg(test)]
pub fn run_query(query: Query<'_>, sink: Pieces, cancel: &CancelToken) -> (Outcome, String) {
    let (outcome, notice, _) = run_query_with_meta(query, Path::new(""), sink, cancel);
    (outcome, notice)
}

/// Sends `query` through the brain router, with the chat's fallback and privacy masking; answer
/// text also arrives at `sink` as it streams. The second value is the router's notice about
/// the answer (fallback, privacy), empty when there is nothing to say.
fn run_query_with_meta(
    query: Query<'_>,
    data_dir: &Path,
    sink: Pieces,
    cancel: &CancelToken,
) -> (Outcome, String, String) {
    let trimmed = query.text.trim();
    if trimmed.starts_with('/') && echo_core::chat::export::parse_command(trimmed).is_some() {
        return (Outcome::HandOffChat(trimmed.to_string()), String::new(), String::new());
    }

    let commands = echo_core::commands::user::active().clone();
    let trail = Arc::new(Mutex::new(Trail::default()));
    let interrupted = Arc::new(AtomicBool::new(false));
    let factory = named(query.factory.clone(), interrupted.clone(), sink.clone());
    let steps = restored(sink, interrupted);
    // A question in a recording's chat is answered like one typed there.
    if let Some(recording) = RecordingChat::of(query.history).filter(|_| !recording_qa::is_command(trimmed, query.voice)) {
        let ask = recording_qa::Ask {
            factory: &factory,
            settings: query.settings,
            provider: &query.settings.ai_provider,
            data_dir,
            chat: &recording,
            question: trimmed,
            steps: &steps,
            trail: &trail,
            cancel,
        };
        let outcome = match recording_qa::answer(&ask) {
            Ok(text) => Outcome::Text(text),
            Err(e) => Outcome::Failed(e),
        };
        let (notice, answered_by) = trail
            .lock()
            .map(|t| (notice(&t, &query.settings.ai_provider, &outcome), t.answered_by.clone()))
            .unwrap_or_default();
        return (outcome, notice, answered_by);
    }
    let masker = Masker::for_chat(query.settings, data_dir, recording_of(query.history).as_deref());
    let llm = brain::chain(&factory, query.settings, &query.settings.ai_provider, &steps, &trail, false, true, &masker);
    let missing = llm.as_ref().err().filter(|m| !m.is_empty()).cloned();
    let router = BrainRouter::new(llm.ok(), Some(Arc::new(CoreCommandDispatcher::new(commands.clone(), None))), None);
    let lang = i18n::language();
    router.set_lang_getter(Arc::new(move || lang));
    router.set_slash_runner(Arc::new(CoreSlashExecutor {
        apps: query.apps.to_vec(),
        projects: query.projects.to_vec(),
        workflows: query.workflows.to_vec(),
        clock: slash_exec::local_clock(),
        ..CoreSlashExecutor::default()
    }));
    let catalog = Catalog::new(
        1,
        query
            .apps
            .iter()
            .map(|a| CatalogApp { slug: a.slug.clone(), name: a.name.clone(), aliases: a.aliases.clone() })
            .collect(),
        query.workflows.iter().map(|w| CatalogFlow { alias: w.alias.clone(), name: w.name.clone() }).collect(),
    )
    // For "open device manager"; not part of the apps the model is told about.
    .with_tools(echo_core::system_tools::available());
    router.set_catalog(Arc::new(move || Some(catalog.clone())));

    let history = model_history(query.history, query.settings);
    let failure = || trail.lock().map(|t| t.failure.clone()).unwrap_or_default();
    let ask = |input: &str| router.process_input_with_history(&history, input, query.voice, cancel);
    let mut routed = ask(query.text);
    // `/ask <question>` is routed once more, as the question itself.
    let question = match &routed {
        Ok(r) => match r.action.as_ref().and_then(|a| a.slash_action.as_ref()) {
            Some(slash::Action::AskAi { prompt }) => Some(prompt.trim().to_string()),
            _ => None,
        },
        Err(_) => None,
    };
    if let Some(question) = question.filter(|q| !q.is_empty()) {
        routed = ask(&question);
    }
    let denied = trail.lock().is_ok_and(|t| t.denied);
    let outcome = match routed {
        _ if denied => Outcome::Failed(tr("Sending cancelled").into()),
        Ok(result) => match result.kind {
            RouteKind::Text => Outcome::Text(result.text),
            RouteKind::Error => Outcome::Failed(missing.unwrap_or(result.text)),
            RouteKind::Action => {
                let action_result = result.action.unwrap_or_default();
                let ctx = RunContext {
                    config: Some(&commands),
                    apps: query.apps,
                    projects: query.projects,
                    workflows: query.workflows,
                    clock: slash_exec::local_clock(),
                };
                match slash_exec::action_from_result(&action_result, &ctx) {
                    // Spoken questions get words; typed ones get the calculator widget.
                    Ok(Some(slash::Action::Calc { .. })) if query.voice => Outcome::Text(action_result.message),
                    // Still `/ask` here: it had no question.
                    Ok(Some(slash::Action::AskAi { .. })) => Outcome::Failed(tr("Usage: /ask <question>").into()),
                    Ok(Some(slash::Action::Unknown { input })) => {
                        Outcome::Failed(tr_args("Unknown command: {input}", &[("input", &input)]))
                    }
                    Ok(Some(slash::Action::Empty)) => {
                        Outcome::Failed(tr("Empty command. Type / to view the list.").into())
                    }
                    Ok(Some(run)) => Outcome::Run(run),
                    Ok(None) => Outcome::Failed(tr("This command is unavailable").into()),
                    Err(err) => Outcome::Failed(err),
                }
            }
        },
        Err(e) => {
            let failure = failure();
            Outcome::Failed(if failure.is_empty() { e.to_string() } else { failure })
        }
    };
    let (notice, answered_by) = trail
        .lock()
        .map(|t| (notice(&t, &query.settings.ai_provider, &outcome), t.answered_by.clone()))
        .unwrap_or_default();
    (outcome, notice, answered_by)
}

/// The same notes the chat puts under an answer. A failure already says why on its own.
fn notice(trail: &Trail, primary: &str, outcome: &Outcome) -> String {
    let mut notes = Vec::new();
    let answered = !matches!(outcome, Outcome::Failed(_));
    if answered && !trail.answered_by.is_empty() && trail.answered_by != primary {
        notes.push(format!("{} {}", tr("Answered by fallback"), provider::label(&trail.answered_by)));
        if !trail.failure.is_empty() {
            notes.push(trail.failure.clone());
        }
    }
    if !trail.warning.is_empty() {
        notes.push(trail.warning.clone());
    }
    notes.join(" · ")
}

fn persist_exchange(
    dir: &Path,
    session_id: &str,
    prompt: &str,
    answer: &str,
    voice: bool,
    answered_by: &str,
) -> Option<String> {
    let storage = DiskStorage::new(dir).ok()?;
    let mut store = ChatStore::open(storage).ok()?;
    let target_id = if session_id.is_empty() { store.active_id().to_owned() } else { session_id.to_owned() };
    let first = store.get_session(&target_id).ok().is_none_or(|s| !s.messages.iter().any(|m| m.role == "user"));
    let user_text = prompt_for_history(prompt);
    let user_msg = ChatMessage {
        role: "user".into(),
        content: user_text.to_owned(),
        kind: "text".into(),
        is_voice: voice,
        ..Default::default()
    };
    let assistant_msg = ChatMessage {
        role: "assistant".into(),
        content: answer.to_owned(),
        kind: "text".into(),
        answered_by: answered_by.to_owned(),
        ..Default::default()
    };
    store.append_message(&target_id, user_msg).ok()?;
    let saved = store.append_message(&target_id, assistant_msg).ok()?;
    if first {
        let _ = store.update_title(&saved.id, &heuristic_title(user_text));
    }
    Some(saved.id)
}

/// What the chat keeps of a widget answer. A generated password is never written down.
fn remembered(widget: &Widget) -> String {
    let now = super::widgets::now_ms();
    match widget {
        Widget::Password { .. } => widget.card(now).title,
        _ => widget.summary(now),
    }
}

fn chat_store<'a>(
    store: &'a mut Option<ChatStore<DiskStorage>>,
    dir: &Path,
) -> Option<&'a mut ChatStore<DiskStorage>> {
    if store.is_none() {
        *store = DiskStorage::new(dir).ok().and_then(|s| ChatStore::open(s).ok());
    }
    store.as_mut()
}

pub enum Job {
    /// Reads the aliases again and, the first time, scans the app catalog.
    Load,
    Ask {
        id: u64,
        text: String,
        voice: bool,
        cancel: CancelToken,
    },
    /// Keeps the active session id aligned with the chat window.
    SyncSession(String),
    /// A picked suggestion that needs no answer.
    Run(Intent),
}

pub enum Reply {
    Sources {
        entries: Arc<Vec<CatalogEntry>>,
        aliases: Vec<UserAlias>,
        workflows: Vec<WorkflowItem>,
    },
    Delta {
        id: u64,
        text: String,
    },
    /// What was streamed so far is void.
    Restart {
        id: u64,
    },
    Switched {
        id: u64,
        name: String,
    },
    /// What the router has to say about the answer that follows.
    Notice {
        id: u64,
        text: String,
    },
    Done {
        id: u64,
        text: String,
        session: Option<String>,
    },
    /// An answer that is not plain text was added to this chat.
    Saved {
        id: u64,
        session: String,
    },
    Failed {
        id: u64,
        message: String,
    },
    /// The answer is a widget card.
    WidgetReady {
        id: u64,
        widget: Box<Widget>,
        effect: Option<Effect>,
        settings_changed: bool,
    },
    /// The query was an action and it has been carried out.
    Performed {
        id: u64,
    },
    OpenSettings {
        id: u64,
    },
    Record {
        id: u64,
        action: RecordAction,
        arg: String,
    },
    ChatCommand {
        id: u64,
        line: String,
    },
}

fn send(tx: &Sender<Reply>, reply: Reply) {
    if tx.send(reply).is_ok() {
        uiloop::post(Event::WorkerReady);
    }
}

pub struct PillWorker {
    pub tx: Sender<Job>,
    pub rx: Receiver<Reply>,
}

impl PillWorker {
    pub fn start(dir: &Path) -> std::io::Result<Self> {
        let (tx, jobs) = mpsc::channel();
        let (replies, rx) = mpsc::channel();
        let dir = dir.to_owned();
        std::thread::Builder::new().name("echo-pill".into()).spawn(move || {
            let mut entries: Option<Arc<Vec<CatalogEntry>>> = None;
            let mut aliases = AliasStore::in_data_dir(&dir);
            let mut store = None;
            while let Ok(job) = jobs.recv() {
                // Following the chat window needs no app scan.
                if let Job::SyncSession(id) = &job {
                    if let Some(store) = chat_store(&mut store, &dir) {
                        let _ = store.set_active_session(id);
                    }
                    continue;
                }
                let catalog = entries.get_or_insert_with(|| {
                    let mut scan = CatalogScanner::new(ScanOptions::default());
                    scan.rescan(&ALL_SOURCES);
                    Arc::new(scan.entries())
                });
                match job {
                    Job::Load => {
                        aliases.load();
                        let workflows = slash_exec::all_workflows(&dir, &aliases);
                        send(
                            &replies,
                            Reply::Sources { entries: catalog.clone(), aliases: aliases.list().to_vec(), workflows },
                        );
                    }
                    Job::SyncSession(_) => {}
                    Job::Run(intent) => spotlight_worker::execute(intent, Operation::Open, catalog, &aliases, &dir),
                    Job::Ask { id, text, voice, cancel } => {
                        if text.trim().starts_with('/')
                            && echo_core::chat::export::parse_command(text.trim()).is_some()
                        {
                            send(&replies, Reply::ChatCommand { id, line: text.trim().to_string() });
                            continue;
                        }
                        aliases.load();
                        let (apps, projects) = slash_exec::split_catalog(catalog);
                        let workflows = slash_exec::all_workflows(&dir, &aliases);
                        let aliases_snapshot = aliases.clone();
                        let catalog_arc = Arc::clone(catalog);
                        let dir_ask = dir.clone();
                        // As in the old Echo, a question goes on in the active chat.
                        let remember = is_conversational(&text);
                        let (session_id, history) = if remember {
                            chat_store(&mut store, &dir)
                                .and_then(|s| s.get_active_session().ok())
                                .map(|s| (s.id, s.messages))
                                .unwrap_or_default()
                        } else {
                            (String::new(), Vec::new())
                        };
                        // Read per question: privacy and provider changes apply at once.
                        let settings = settings_store::load(&dir).0;
                        let replies = replies.clone();
                        // Its own thread: a slow model must not hold up launches.
                        let spawned = std::thread::Builder::new().name("echo-pill-ask".into()).spawn(move || {
                            let deltas = Mutex::new(replies.clone());
                            let sink: Pieces = Arc::new(move |piece| {
                                if let Ok(tx) = deltas.lock() {
                                    send(
                                        &tx,
                                        match piece {
                                            Piece::Text(text) => Reply::Delta { id, text },
                                            Piece::Restart => Reply::Restart { id },
                                            Piece::Switched(name) => Reply::Switched { id, name },
                                        },
                                    );
                                }
                            });
                            let query = Query {
                                text: &text,
                                voice,
                                settings: &settings,
                                factory: &provider::system_factory(),
                                apps: &apps,
                                projects: &projects,
                                workflows: &workflows,
                                history: &history,
                            };
                            let (outcome, notice, answered_by) = run_query_with_meta(query, &dir_ask, sink, &cancel);
                            if cancel.is_cancelled() {
                                return;
                            }
                            if !notice.is_empty() {
                                send(&replies, Reply::Notice { id, text: notice });
                            }
                            let reply = match outcome {
                                Outcome::Text(answer) => Reply::Done { id, text: answer, session: None },
                                Outcome::HandOffChat(line) => Reply::ChatCommand { id, line },
                                Outcome::Failed(message) => Reply::Failed { id, message },
                                Outcome::Run(action) => match slash_exec::execute_action(
                                    action,
                                    &text,
                                    Surface::Pill,
                                    &dir_ask,
                                    &catalog_arc,
                                    &aliases_snapshot,
                                    false,
                                ) {
                                    ActionExec::Widget { widget, effect, settings_changed } => {
                                        Reply::WidgetReady { id, widget, effect, settings_changed }
                                    }
                                    ActionExec::Performed => Reply::Performed { id },
                                    ActionExec::OpenSettings => Reply::OpenSettings { id },
                                    ActionExec::Record { action, arg } => Reply::Record { id, action, arg },
                                    ActionExec::ScreenCapture { .. } => {
                                        Reply::ChatCommand { id, line: text.trim().to_string() }
                                    }
                                    ActionExec::HandOffChat(line) => Reply::ChatCommand { id, line },
                                    ActionExec::AskAi(prompt) => Reply::ChatCommand { id, line: prompt },
                                    ActionExec::Failed(message) => Reply::Failed { id, message },
                                },
                            };
                            let mut reply = reply;
                            let answer = match &reply {
                                Reply::Done { text, .. } => Some(text.clone()),
                                Reply::WidgetReady { widget, .. } => Some(remembered(widget)),
                                Reply::Performed { .. } | Reply::OpenSettings { .. } | Reply::Record { .. } => {
                                    Some(tr("Command completed successfully").to_string())
                                }
                                // The chat keeps its own record of what it is handed.
                                _ => None,
                            };
                            if let Some(answer) = answer.filter(|_| remember) {
                                let saved =
                                    persist_exchange(&dir_ask, &session_id, &text, &answer, voice, &answered_by);
                                match (&mut reply, saved) {
                                    (Reply::Done { session, .. }, saved) => *session = saved,
                                    (_, Some(session)) => send(&replies, Reply::Saved { id, session }),
                                    (_, None) => {}
                                }
                            }
                            send(&replies, reply);
                        });
                        if let Err(e) = spawned {
                            echo_platform::warn!("pill: cannot start a request: {e}");
                        }
                    }
                }
            }
        })?;
        Ok(Self { tx, rx })
    }
}

/// Language code the resolver and the suggestions expect.
pub fn lang_code() -> &'static str {
    match i18n::language() {
        Language::Uk => "uk",
        Language::En => "en",
    }
}

#[cfg(test)]
mod tests;
