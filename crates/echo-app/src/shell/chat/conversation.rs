//! The chats and the one answer in flight. No window here.

use super::{
    brain::{self, Apps, Job, Projects},
    provider::{self, Factory},
    storage::DiskStorage,
};
use crate::shell::recording_qa::RecordingChat;
use echo_brain::http::CancelToken;
use echo_core::{
    chat::{
        heuristic_title,
        stream::{can_continue, Reply},
        ChatMessage, ChatSessionHeader, ChatStore, FileAttachment,
    },
    i18n::tr,
    provider_chain,
    settings::Settings,
    slash,
    widgets::{Effect, Widget},
};
use echo_platform::warn;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{mpsc::Receiver, Arc},
};

/// Marks a message the ChatGPT plan's limit cut off.
pub const PLAN_LIMIT_KEY: &str = "plan_limit";

struct Live {
    reply: Reply,
    cancel: CancelToken,
    updates: Receiver<(u64, brain::Event)>,
    /// The answer turned out to be an action.
    action: Option<Box<slash::Action>>,
}

/// Work an answer asked the window to do.
#[allow(clippy::large_enum_variant)]
pub enum Todo {
    /// A widget message was added; `effect` is what it needs to run.
    Widget { session: String, id: String, widget: Widget, effect: Option<Effect> },
    /// A program or page to open.
    Launch(slash::Action),
}

pub struct Conversation {
    store: ChatStore<DiskStorage>,
    /// Finished messages of the open chat.
    messages: Vec<ChatMessage>,
    pub headers: Vec<ChatSessionHeader>,
    current: String,
    live: Option<Live>,
    generation: u64,
    /// Bumped when another chat is opened.
    pub revision: u64,
    pub settings: Settings,
    pub provider: String,
    /// The provider that will really answer; empty when none is configured.
    answering: String,
    factory: Factory,
    dir: PathBuf,
    /// Installed apps, for "open ..." requests; empty until the window sets it.
    pub apps: Apps,
    /// Indexed projects, for `/project` / `/code`; empty until the window sets it.
    pub projects: Projects,
    todo: Vec<Todo>,
}

impl Conversation {
    /// What a worker needs to ask the answering provider for its models.
    pub fn lister(&self) -> (Factory, String, Settings) {
        (self.factory.clone(), self.answering.clone(), self.settings.clone())
    }

    pub fn answering(&self) -> &str {
        &self.answering
    }

    /// The router's own order, asked of the same factory: the first provider it can build.
    pub fn refresh_answering(&mut self) {
        let s = &self.settings;
        let names = provider_chain::names(&self.provider, &s.fallback_provider, s.enable_offline_fallback);
        let found = names.into_iter().find(|name| (self.factory)(name, s).is_ok());
        self.answering = found.unwrap_or_default().to_owned();
    }

    pub fn set_provider(&mut self, provider: &str) {
        self.provider = provider.to_owned();
        self.refresh_answering();
    }

    /// Takes changed settings; a newly picked provider replaces the chat's choice.
    pub fn set_settings(&mut self, settings: &Settings) {
        if settings.ai_provider != self.settings.ai_provider {
            self.provider = settings.ai_provider.clone();
        }
        self.settings = settings.clone();
        self.refresh_answering();
    }

    pub fn open(dir: &Path, settings: Settings, factory: Factory) -> io::Result<Self> {
        let mut store = ChatStore::open(DiskStorage::new(dir)?)?;
        let session = store.get_active_session()?;
        let provider = settings.ai_provider.clone();
        let mut this = Self {
            headers: store.list_headers()?,
            store,
            messages: session.messages,
            current: session.id,
            live: None,
            generation: 0,
            revision: 1,
            settings,
            provider,
            answering: String::new(),
            factory,
            dir: dir.to_owned(),
            apps: Arc::new(Vec::new),
            projects: Arc::new(Vec::new),
            todo: Vec::new(),
        };
        this.revision = 1;
        this.refresh_answering();
        Ok(this)
    }

    pub fn current(&self) -> &str {
        &self.current
    }

    /// The open chat, including the answer being written.
    pub fn messages(&self) -> impl Iterator<Item = &ChatMessage> {
        let live = self.live.as_ref().filter(|l| l.reply.session == self.current).map(|l| &l.reply.message);
        self.messages.iter().chain(live)
    }

    /// An answer is being written into the open chat.
    pub fn is_streaming(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.reply.session == self.current)
    }

    /// Any answer is being written, shown or not.
    pub fn is_busy(&self) -> bool {
        self.live.is_some()
    }

    pub fn can_continue(&self) -> bool {
        !self.is_streaming() && can_continue(&self.messages)
    }

    pub fn send(&mut self, text: &str, attachments: Vec<FileAttachment>) -> io::Result<()> {
        self.send_as(text, None, attachments)
    }

    /// As `send`, but the model is asked `prompt` while the chat keeps the shorter `text`.
    pub fn send_as(&mut self, text: &str, prompt: Option<&str>, attachments: Vec<FileAttachment>) -> io::Result<()> {
        let text = text.trim();
        if text.is_empty() && attachments.is_empty() {
            return Ok(());
        }
        self.cancel();
        let first = !self.messages.iter().any(|m| m.role == "user");
        let message = ChatMessage {
            role: "user".into(),
            content: text.into(),
            kind: "text".into(),
            attachments: attachments.clone(),
            ..Default::default()
        };
        let session = self.store.append_message(&self.current, message)?;
        self.messages = session.messages;
        if first {
            let title = attachments.first().filter(|_| text.is_empty()).map_or(text, |a| a.name.as_str());
            self.store.update_title(&self.current, &heuristic_title(title))?;
        }
        self.touch_header()?;
        // An attachment without words still needs a turn to hang on.
        let mut history = self.messages.clone();
        if let Some(last) = history.last_mut().filter(|m| m.content.is_empty()) {
            last.content = tr("See the attached files.").into();
        }
        if let (Some(last), Some(prompt)) = (history.last_mut(), prompt) {
            last.content = prompt.into();
        }
        let answer = ChatMessage {
            id: format!("{}-a", self.messages.last().map_or("", |m| m.id.as_str())),
            role: "assistant".into(),
            kind: "text".into(),
            answered_by: self.provider.clone(),
            ..Default::default()
        };
        self.start(&history, answer, attachments, false);
        Ok(())
    }

    /// A command answered by a widget: the typed line and the widget, nothing sent. Returns the
    /// widget message's id.
    pub fn add_widget(&mut self, line: &str, widget: &Widget) -> io::Result<String> {
        self.cancel();
        let trimmed = line.trim();
        let first = !trimmed.is_empty() && !self.messages.iter().any(|m| m.role == "user");
        let content = serde_json::to_string(widget)?;
        if !trimmed.is_empty() {
            let user_msg =
                ChatMessage { role: "user".into(), content: trimmed.into(), kind: "text".into(), ..Default::default() };
            self.messages = self.store.append_message(&self.current, user_msg)?.messages;
        }
        let assistant_msg =
            ChatMessage { role: "assistant".into(), content, kind: "widget".into(), ..Default::default() };
        self.messages = self.store.append_message(&self.current, assistant_msg)?.messages;
        if first {
            self.store.update_title(&self.current, &heuristic_title(trimmed))?;
        }
        self.touch_header()?;
        Ok(self.messages.last().map(|m| m.id.clone()).unwrap_or_default())
    }

    /// Saves what a widget of chat `session` shows now.
    pub fn save_widget(&mut self, session: &str, id: &str, widget: &Widget) -> io::Result<()> {
        let Some(mut message) = self.store.get_session(session)?.messages.into_iter().find(|m| m.id == id) else {
            return Ok(());
        };
        message.content = serde_json::to_string(widget)?;
        let saved = self.store.update_message(session, message)?;
        if session == self.current {
            self.messages = saved.messages;
        }
        Ok(())
    }

    /// A new chat holding a question answered elsewhere (the pill). Nothing is sent.
    pub fn import_exchange(&mut self, prompt: &str, answer: &str) -> io::Result<()> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Ok(());
        }
        self.new_chat()?;
        for (role, content) in [("user", prompt), ("assistant", answer.trim())] {
            if content.is_empty() {
                continue;
            }
            let message =
                ChatMessage { role: role.into(), content: content.into(), kind: "text".into(), ..Default::default() };
            self.messages = self.store.append_message(&self.current, message)?.messages;
        }
        self.store.update_title(&self.current, &heuristic_title(prompt))?;
        self.revision += 1;
        self.touch_header()
    }

    /// Goes on with the cut-off last answer.
    pub fn resume(&mut self) {
        if !self.can_continue() {
            return;
        }
        let history = self.messages.clone();
        let Some(answer) = self.messages.pop() else { return };
        self.start(&history, answer, Vec::new(), true);
    }

    fn start(
        &mut self,
        history: &[ChatMessage],
        answer: ChatMessage,
        attachments: Vec<FileAttachment>,
        continuing: bool,
    ) {
        self.generation += 1;
        let turns = brain::turns(history, &self.provider, self.settings.chat_history_limit, continuing);
        let cancel = CancelToken::new();
        let job = Job {
            generation: self.generation,
            provider: self.provider.clone(),
            settings: self.settings.clone(),
            turns,
            attachments,
            continuing,
            recording: RecordingChat::of(history).map(|mut chat| {
                // The question itself travels with the turns.
                if !continuing {
                    chat.history.pop();
                }
                chat
            }),
            dir: self.dir.clone(),
            apps: self.apps.clone(),
            projects: self.projects.clone(),
        };
        let updates = brain::start(self.factory.clone(), job, cancel.clone());
        let reply = Reply::new(self.generation, self.current.clone(), answer);
        self.live = Some(Live { reply, cancel, updates, action: None });
    }

    /// Applies what the worker sent; true when the open chat changed.
    pub fn poll(&mut self) -> bool {
        let Some(live) = &mut self.live else { return false };
        let mut changed = false;
        for (generation, event) in live.updates.try_iter() {
            match event {
                brain::Event::Update(update) => changed |= live.reply.apply(generation, update),
                brain::Event::Action(action) if generation == live.reply.generation => live.action = Some(action),
                brain::Event::Action(_) => {}
            }
        }
        changed &= live.reply.session == self.current;
        if !live.reply.is_live() {
            self.finish();
        }
        changed
    }

    pub fn take_todo(&mut self) -> Vec<Todo> {
        std::mem::take(&mut self.todo)
    }

    /// Stops the answer in flight and keeps what arrived.
    pub fn cancel(&mut self) {
        self.poll();
        if let Some(live) = &mut self.live {
            live.cancel.cancel();
            live.reply.cancel();
            self.finish();
        }
    }

    fn finish(&mut self) {
        let Some(live) = self.live.take() else { return };
        let session = live.reply.session.clone();
        let mut todo = None;
        let message = match live.action {
            Some(action) => {
                let mut message = live.reply.message.clone();
                match Widget::from_action(&action, crate::shell::widgets::now_ms()) {
                    Some((widget, effect)) => {
                        message.kind = "widget".into();
                        message.content = serde_json::to_string(&widget).unwrap_or_default();
                        let (session, id) = (session.clone(), message.id.clone());
                        todo = Some(Todo::Widget { session, id, widget, effect });
                    }
                    None => todo = Some(Todo::Launch(*action)),
                }
                Some(message)
            }
            None => live.reply.into_message(),
        };
        self.todo.extend(todo);
        let Some(mut message) = message else { return };
        let failure = if message.kind == "error" { &message.content } else { &message.fallback_notice };
        if failure.contains(tr(provider::PLAN_LIMIT)) {
            message.extra.insert(PLAN_LIMIT_KEY.into(), true.into());
        }
        match self.store.update_message(&session, message) {
            Ok(saved) if session == self.current => self.messages = saved.messages,
            Ok(_) => {}
            Err(e) => warn!("chat: cannot save the answer: {e}"),
        }
        if let Err(e) = self.touch_header() {
            warn!("chat: history: {e}");
        }
    }

    /// Refreshes the open chat's history row without reading every file again.
    fn touch_header(&mut self) -> io::Result<()> {
        let session = self.store.get_session(&self.current)?;
        self.headers.retain(|h| h.id != session.id);
        self.headers.insert(
            0,
            ChatSessionHeader {
                recording_id: session.recording_id,
                id: session.id,
                title: session.title,
                favorite: session.favorite,
                updated_at: session.updated_at,
                msg_count: session.messages.len(),
            },
        );
        Ok(())
    }

    pub fn new_chat(&mut self) -> io::Result<()> {
        // An untouched chat is already the new one.
        if self.messages.is_empty() && !self.is_streaming() {
            return Ok(());
        }
        let session = self.store.create_session(tr("New chat"))?;
        self.current = session.id;
        self.messages = session.messages;
        self.revision += 1;
        self.touch_header()
    }

    pub fn select(&mut self, id: &str) -> io::Result<()> {
        if id == self.current {
            return Ok(());
        }
        let mut session = self.store.set_active_session(id)?;
        // The message being continued lives in the reply, not in the chat shown.
        if let Some(live) = self.live.as_ref().filter(|l| l.reply.session == id) {
            session.messages.retain(|m| m.id != live.reply.message.id);
        }
        self.current = session.id;
        self.messages = session.messages;
        self.revision += 1;
        Ok(())
    }

    pub fn reload_session(&mut self, id: &str, switch: bool) -> io::Result<bool> {
        self.headers = self.store.list_headers()?;
        if !switch && id != self.current {
            return Ok(false);
        }
        let mut session = if switch {
            self.store.set_active_session(id)?
        } else {
            self.store.get_session(id)?
        };
        if let Some(live) = self.live.as_ref().filter(|l| l.reply.session == session.id) {
            session.messages.retain(|m| m.id != live.reply.message.id);
        }
        let changed = switch || session.messages.len() != self.messages.len();
        self.current = session.id;
        self.messages = session.messages;
        if switch {
            self.revision += 1;
        }
        Ok(changed)
    }

    /// Ids of the chats whose title or messages hold `query`.
    pub fn search(&self, query: &str) -> io::Result<std::collections::HashSet<String>> {
        Ok(self.store.search(query)?.into_iter().map(|h| h.id).collect())
    }

    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> io::Result<()> {
        self.store.set_favorite(id, favorite)?;
        if let Some(h) = self.headers.iter_mut().find(|h| h.id == id) {
            h.favorite = favorite;
        }
        Ok(())
    }

    pub fn rename(&mut self, id: &str, title: &str) -> io::Result<()> {
        self.store.rename_session(id, title)?;
        self.headers = self.store.list_headers()?;
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> io::Result<()> {
        if self.live.as_ref().is_some_and(|l| l.reply.session == id) {
            if let Some(live) = self.live.take() {
                live.cancel.cancel();
            }
        }
        self.store.delete_session(id)?;
        self.headers = self.store.list_headers()?;
        if id == self.current {
            self.current = self.store.active_id().to_owned();
            self.messages = self.store.get_session(&self.current)?.messages;
            self.revision += 1;
        }
        Ok(())
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::chat::provider::fake::FakeProvider;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    fn home(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-chat-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn factory(chunks: &'static [&'static str], delay: u64, fail: Option<&'static str>) -> Factory {
        Arc::new(move |_, _| {
            Ok(Arc::new(FakeProvider {
                chunks: chunks.iter().map(|s| (*s).to_owned()).collect(),
                delay: Duration::from_millis(delay),
                fail: fail.map(str::to_owned),
            }))
        })
    }

    fn wait(c: &mut Conversation, until: impl Fn(&Conversation) -> bool) {
        let started = Instant::now();
        while !until(c) {
            assert!(started.elapsed() < Duration::from_secs(10), "stream did not finish");
            std::thread::sleep(Duration::from_millis(5));
            c.poll();
        }
    }

    #[test]
    fn the_chip_names_the_provider_that_can_answer() {
        let dir = home("chip");
        // Stands for the saved keys and local files: only these can be built.
        let only = |usable: &'static [&'static str]| -> Factory {
            let all = factory(&[], 0, None);
            Arc::new(move |name, s| if usable.contains(&name) { all(name, s) } else { Err("no key".into()) })
        };
        let answering = |settings: Settings, usable| {
            Conversation::open(&dir, settings, only(usable)).unwrap().answering().to_owned()
        };
        let s = Settings::default();
        assert_eq!(answering(s.clone(), &[]), "");
        assert_eq!(answering(s.clone(), &["gemini", "local"]), "gemini");
        assert_eq!(answering(s.clone(), &["local"]), "local");
        assert_eq!(answering(Settings { enable_offline_fallback: false, ..s.clone() }, &["local"]), "");
        assert_eq!(answering(Settings { ai_provider: "claude".into(), ..s.clone() }, &["claude"]), "claude");
        let mut c = Conversation::open(&dir, s.clone(), only(&["openai"])).unwrap();
        assert_eq!(c.answering(), "");
        c.set_settings(&Settings { ai_provider: "openai".into(), ..s });
        assert_eq!(c.answering(), "openai");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sends_streams_and_persists() {
        let dir = home("send");
        let mut c = Conversation::open(&dir, Settings::default(), factory(&["Hel", "lo"], 1, None)).unwrap();
        c.send("  hi there ", Vec::new()).unwrap();
        assert!(c.is_streaming());
        wait(&mut c, |c| !c.is_busy());
        let text: Vec<_> = c.messages().map(|m| m.content.clone()).collect();
        assert_eq!(text, ["hi there", "Hello"]);
        assert_eq!(c.headers[0].title, "hi there");
        assert!(!c.can_continue());
        drop(c);
        let c = Conversation::open(&dir, Settings::default(), factory(&[], 0, None)).unwrap();
        assert_eq!(c.messages().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_keeps_the_part_and_continue_appends() {
        let dir = home("cancel");
        let mut c = Conversation::open(&dir, Settings::default(), factory(&["one ", "two "], 150, None)).unwrap();
        c.send("count", Vec::new()).unwrap();
        wait(&mut c, |c| c.messages().last().is_some_and(|m| !m.content.is_empty() && m.role == "assistant"));
        c.cancel();
        assert!(!c.is_busy());
        assert!(c.can_continue());
        let kept = c.messages().last().unwrap().content.clone();
        c.resume();
        assert_eq!(c.messages().count(), 2);
        wait(&mut c, |c| !c.is_busy());
        assert_eq!(c.messages().last().unwrap().content, format!("{kept}one two "));
        assert_eq!(c.messages().count(), 2);
        assert!(!c.can_continue());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failure_is_shown_and_left_out_of_history() {
        let dir = home("fail");
        let mut c = Conversation::open(&dir, Settings::default(), factory(&[], 0, Some("no network"))).unwrap();
        c.send("q", Vec::new()).unwrap();
        wait(&mut c, |c| !c.is_busy());
        let last = c.messages().last().unwrap();
        assert_eq!(last.kind, "error");
        assert!(last.content.contains("no network"));
        let history: Vec<_> = c.messages().cloned().collect();
        assert_eq!(brain::turns(&history, "gemini", 50, false).len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_used_up_plan_is_said_plainly_and_marks_the_answer() {
        let dir = home("plan");
        let s = Settings { ai_provider: "chatgpt".into(), enable_offline_fallback: false, ..Settings::default() };
        let fail = "subscription_sharing_usage_limit_exceeded: Usage limit exceeded";
        let mut c = Conversation::open(&dir, s, factory(&[], 0, Some(fail))).unwrap();
        c.send("why is the sky blue", Vec::new()).unwrap();
        wait(&mut c, |c| !c.is_busy());
        let last = c.messages().last().unwrap();
        assert_eq!(last.content, "ChatGPT: Your ChatGPT plan's usage limit is used up.");
        assert_eq!(last.extra.get(PLAN_LIMIT_KEY), Some(&true.into()));
        assert!(!c.can_continue());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn handoff_from_the_pill_makes_a_new_chat_without_sending() {
        let dir = home("handoff");
        let mut c = Conversation::open(&dir, Settings::default(), factory(&["ok"], 1, None)).unwrap();
        c.send("earlier", Vec::new()).unwrap();
        wait(&mut c, |c| !c.is_busy());
        let earlier = c.current().to_owned();
        c.import_exchange(" why? ", "because").unwrap();
        assert_ne!(c.current(), earlier);
        assert!(!c.is_busy());
        let text: Vec<_> = c.messages().map(|m| (m.role.clone(), m.content.clone())).collect();
        assert_eq!(text, [("user".into(), "why?".into()), ("assistant".into(), "because".into())]);
        assert_eq!(c.headers[0].title, "why?");
        c.import_exchange("", "ignored").unwrap();
        assert_eq!(c.messages().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn switching_chats_keeps_the_answer_in_its_own() {
        let dir = home("switch");
        let mut c = Conversation::open(&dir, Settings::default(), factory(&["ok"], 100, None)).unwrap();
        c.send("first", Vec::new()).unwrap();
        let first = c.current().to_owned();
        c.new_chat().unwrap();
        assert_eq!(c.messages().count(), 0);
        wait(&mut c, |c| !c.is_busy());
        assert_eq!(c.messages().count(), 0);
        c.select(&first).unwrap();
        assert_eq!(c.messages().last().unwrap().content, "ok");
        c.set_favorite(&first, true).unwrap();
        c.delete(&first).unwrap();
        assert!(c.headers.iter().all(|h| h.id != first));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sends_attachments_with_message_and_uses_filename_for_empty_prompt_title() {
        let dir = home("attach");
        let file_path = dir.join("notes.txt");
        std::fs::write(&file_path, "hello attachment").unwrap();
        let file = FileAttachment {
            name: "notes.txt".into(),
            path: file_path.to_string_lossy().into_owned(),
            size: 16,
            mime_type: "text/plain".into(),
        };
        let mut c = Conversation::open(&dir, Settings::default(), factory(&["got it"], 1, None)).unwrap();
        c.send("", vec![file.clone()]).unwrap();
        wait(&mut c, |c| !c.is_busy());
        let msgs: Vec<_> = c.messages().cloned().collect();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].attachments, vec![file]);
        assert_eq!(msgs[1].content, "got it");
        assert_eq!(c.headers[0].title, "notes.txt");
        let _ = std::fs::remove_dir_all(dir);
    }
}
