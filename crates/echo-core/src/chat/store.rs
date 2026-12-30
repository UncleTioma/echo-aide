use super::{ChatMessage, ChatSession, ChatSessionHeader};
use crate::i18n::tr;
use std::{collections::BTreeMap, io};

/// IDs and RFC3339 clock values come from the host, keeping the core deterministic.
/// All IDs are validated before reaching storage. Writes must atomically replace
/// one `chats/<id>.json`; failures must leave the previous document intact.
pub trait ChatStorage {
    fn list_ids(&self) -> io::Result<Vec<String>>;
    fn read(&self, id: &str) -> io::Result<Vec<u8>>;
    fn write_atomic(&mut self, id: &str, json: &[u8]) -> io::Result<()>;
    fn remove(&mut self, id: &str) -> io::Result<()>;
    fn now(&self) -> String;
    fn new_id(&mut self) -> String;
}

pub struct ChatStore<S> {
    storage: S,
    active_id: String,
    last_active: i128,
}

pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.chars().any(|c| "/\\:".contains(c) || c.is_control())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// UTC nanoseconds for ordering offset timestamps and measuring inactivity.
/// Original timestamp strings are retained verbatim for import/export.
pub fn timestamp_key(value: &str) -> Option<i128> {
    let b = value.as_bytes();
    if b.len() < 20
        || b.get(4) != Some(&b'-')
        || b.get(7) != Some(&b'-')
        || b.get(10) != Some(&b'T')
        || b.get(13) != Some(&b':')
        || b.get(16) != Some(&b':')
    {
        return None;
    }
    let number = |start: usize, end: usize| -> Option<i128> {
        let digits = b.get(start..end)?;
        if !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        digits.iter().try_fold(0i128, |n, d| Some(n * 10 + i128::from(d - b'0')))
    };
    let mut year = number(0, 4)?;
    let month = number(5, 7)?;
    let day = number(8, 10)?;
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=days).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut at = 19;
    let mut nanos = 0;
    if b.get(at) == Some(&b'.') {
        at += 1;
        let start = at;
        while b.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        if at == start || at - start > 9 {
            return None;
        }
        nanos = number(start, at)? * 10i128.pow((9 - (at - start)) as u32);
    }
    let offset = match b.get(at) {
        Some(b'Z') if at + 1 == b.len() => 0,
        Some(sign @ (b'+' | b'-')) if at + 6 == b.len() && b.get(at + 3) == Some(&b':') => {
            let h = number(at + 1, at + 3)?;
            let m = number(at + 4, at + 6)?;
            if h > 23 || m > 59 {
                return None;
            }
            (h * 60 + m) * 60 * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    year -= i128::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(((days * 24 + hour) * 3600 + minute * 60 + second - offset) * 1_000_000_000 + nanos)
}

impl<S: ChatStorage> ChatStore<S> {
    pub fn open(storage: S) -> io::Result<Self> {
        let last_active = timestamp_key(&storage.now()).ok_or_else(|| invalid("invalid clock timestamp"))?;
        let mut store = Self { storage, active_id: String::new(), last_active };
        store.active_id = store.list_headers()?.first().map(|h| h.id.clone()).unwrap_or_default();
        if store.active_id.is_empty() {
            store.create_session(tr("New chat"))?;
        }
        Ok(store)
    }

    pub fn into_storage(self) -> S {
        self.storage
    }
    pub fn storage_mut(&mut self) -> &mut S {
        &mut self.storage
    }
    pub fn active_id(&self) -> &str {
        &self.active_id
    }

    pub fn get_session(&self, id: &str) -> io::Result<ChatSession> {
        if !valid_session_id(id) {
            return Err(invalid("invalid session id"));
        }
        let session: ChatSession = serde_json::from_slice(&self.storage.read(id)?)?;
        if session.id != id {
            return Err(invalid("session id does not match its file"));
        }
        Ok(session)
    }

    fn save(&mut self, session: &ChatSession) -> io::Result<()> {
        if !valid_session_id(&session.id) {
            return Err(invalid("invalid session id"));
        }
        let json = serde_json::to_vec_pretty(session)?;
        self.storage.write_atomic(&session.id, &json)
    }

    fn now(&self) -> io::Result<(String, i128)> {
        let now = self.storage.now();
        let key = timestamp_key(&now).ok_or_else(|| invalid("invalid clock timestamp"))?;
        Ok((now, key))
    }

    fn fresh_id(&mut self) -> io::Result<String> {
        let id = self.storage.new_id();
        if !valid_session_id(&id) {
            return Err(invalid("invalid generated id"));
        }
        Ok(id)
    }

    fn create(&mut self, title: &str, recording_id: &str) -> io::Result<ChatSession> {
        let (now, _) = self.now()?;
        let id = self.fresh_id()?;
        match self.storage.read(&id) {
            Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "duplicate generated id")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let mut session = ChatSession {
            id,
            title: if title.trim().is_empty() { tr("New chat").into() } else { title.trim().into() },
            recording_id: recording_id.into(),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..Default::default()
        };
        if !recording_id.is_empty() {
            session.messages.push(ChatMessage {
                id: self.fresh_id()?,
                role: "assistant".into(),
                kind: "recording".into(),
                widget_type: "recording".into(),
                widget_data: BTreeMap::from([("recording_id".into(), recording_id.into())]),
                created_at: now,
                ..Default::default()
            });
        }
        self.save(&session)?;
        Ok(session)
    }

    pub fn create_session(&mut self, title: &str) -> io::Result<ChatSession> {
        let session = self.create(title, "")?;
        self.active_id = session.id.clone();
        self.last_active = timestamp_key(&session.updated_at).ok_or_else(|| invalid("invalid timestamp"))?;
        Ok(session)
    }

    pub fn create_recording_session(&mut self, title: &str, recording_id: &str) -> io::Result<ChatSession> {
        if recording_id.is_empty() {
            return Err(invalid("empty recording id"));
        }
        self.create(title, recording_id)
    }

    pub fn get_active_session(&mut self) -> io::Result<ChatSession> {
        match self.get_session(&self.active_id) {
            Ok(session) => Ok(session),
            Err(e)
                if self.active_id.is_empty()
                    || matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidData) =>
            {
                self.create_session(tr("New chat"))
            }
            Err(e) => Err(e),
        }
    }

    pub fn set_active_session(&mut self, id: &str) -> io::Result<ChatSession> {
        let session = self.get_session(id)?;
        let (_, now) = self.now()?;
        self.active_id = id.into();
        self.last_active = now;
        Ok(session)
    }

    pub fn check_inactivity_and_rotate(&mut self) -> io::Result<ChatSession> {
        let (_, now) = self.now()?;
        let current = self.get_active_session()?;
        if now - self.last_active > 30 * 60 * 1_000_000_000 && !current.messages.is_empty() {
            return self.create_session(tr("New chat"));
        }
        self.last_active = now;
        Ok(current)
    }

    fn target(&mut self, id: &str) -> io::Result<ChatSession> {
        if id.is_empty() {
            self.get_active_session()
        } else {
            self.get_session(id)
        }
    }

    pub fn append_message(&mut self, id: &str, mut message: ChatMessage) -> io::Result<ChatSession> {
        let mut session = self.target(id)?;
        let (now, key) = self.now()?;
        if message.id.is_empty() {
            message.id = self.fresh_id()?;
        }
        if message.created_at.is_empty() {
            message.created_at = now.clone();
        }
        session.messages.push(message);
        session.updated_at = now;
        self.save(&session)?;
        self.last_active = key;
        Ok(session)
    }

    pub fn update_message(&mut self, id: &str, message: ChatMessage) -> io::Result<ChatSession> {
        let mut session = self.target(id)?;
        let (now, key) = self.now()?;
        if let Some(old) = session.messages.iter_mut().find(|m| m.id == message.id) {
            *old = message;
        } else {
            session.messages.push(message);
        }
        session.updated_at = now;
        self.save(&session)?;
        self.last_active = key;
        Ok(session)
    }

    pub fn update_title(&mut self, id: &str, title: &str) -> io::Result<()> {
        self.title(id, title, false)
    }
    pub fn rename_session(&mut self, id: &str, title: &str) -> io::Result<()> {
        self.title(id, title, true)
    }

    fn title(&mut self, id: &str, title: &str, manual: bool) -> io::Result<()> {
        if title.trim().is_empty() {
            return if manual { Err(invalid("empty chat title")) } else { Ok(()) };
        }
        let mut session = self.get_session(id)?;
        if !manual && session.manual_title {
            return Ok(());
        }
        session.title = title.trim().into();
        if manual {
            session.manual_title = true;
        } else {
            session.updated_at = self.now()?.0;
        }
        self.save(&session)
    }

    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> io::Result<()> {
        let mut session = self.get_session(id)?;
        if session.favorite == favorite {
            return Ok(());
        }
        session.favorite = favorite;
        self.save(&session)
    }

    pub fn update_recording(&mut self, id: &str, title: &str, transcript: &str) -> io::Result<ChatSession> {
        let mut session = self.get_session(id)?;
        if !session.manual_title {
            session.title = title.into();
        }
        if let Some(message) = session.messages.iter_mut().find(|m| m.widget_type == "recording") {
            message.content = transcript.into();
        }
        session.updated_at = self.now()?.0;
        self.save(&session)?;
        Ok(session)
    }

    pub fn delete_session(&mut self, id: &str) -> io::Result<()> {
        if !valid_session_id(id) {
            return Err(invalid("invalid session id"));
        }
        match self.storage.remove(id) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if self.active_id == id {
            self.active_id.clear();
            // Go selects the first filename, rather than the most recent chat.
            let mut ids = self.storage.list_ids()?;
            ids.sort();
            self.active_id = ids.into_iter().find(|id| self.get_session(id).is_ok()).unwrap_or_default();
            if self.active_id.is_empty() {
                self.create_session(tr("New chat"))?;
            }
        }
        Ok(())
    }

    pub fn list_headers(&self) -> io::Result<Vec<ChatSessionHeader>> {
        self.search("")
    }

    /// Case-insensitive substring search covers titles and message text.
    pub fn search(&self, query: &str) -> io::Result<Vec<ChatSessionHeader>> {
        let query = query.trim().to_lowercase();
        let mut headers = Vec::new();
        for id in self.storage.list_ids()? {
            let Ok(s) = self.get_session(&id) else {
                continue;
            };
            if !query.is_empty()
                && !s.title.to_lowercase().contains(&query)
                && !s.messages.iter().any(|m| m.content.to_lowercase().contains(&query))
            {
                continue;
            }
            headers.push(ChatSessionHeader {
                recording_id: s.recording_id,
                id: s.id,
                title: s.title,
                favorite: s.favorite,
                updated_at: s.updated_at,
                msg_count: s.messages.len(),
            });
        }
        headers.sort_by(|a, b| {
            timestamp_key(&b.updated_at).cmp(&timestamp_key(&a.updated_at)).then_with(|| a.id.cmp(&b.id))
        });
        Ok(headers)
    }
}
