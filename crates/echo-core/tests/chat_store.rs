use echo_core::chat::*;
use std::{collections::BTreeMap, io};

#[derive(Default)]
struct MemoryStorage {
    files: BTreeMap<String, Vec<u8>>,
    clock: String,
    sequence: u64,
    fail_write: bool,
    fail_remove: bool,
    fail_list: bool,
}
impl MemoryStorage {
    fn new() -> Self {
        Self { clock: "2026-12-26T12:00:00Z".into(), ..Default::default() }
    }
}
impl ChatStorage for MemoryStorage {
    fn list_ids(&self) -> io::Result<Vec<String>> {
        if self.fail_list {
            return Err(io::Error::other("list failed"));
        }
        Ok(self.files.keys().cloned().collect())
    }
    fn read(&self, id: &str) -> io::Result<Vec<u8>> {
        self.files.get(id).cloned().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
    fn write_atomic(&mut self, id: &str, json: &[u8]) -> io::Result<()> {
        if self.fail_write {
            return Err(io::Error::other("write failed"));
        }
        self.files.insert(id.into(), json.to_vec());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> io::Result<()> {
        if self.fail_remove {
            return Err(io::Error::other("remove failed"));
        }
        self.files.remove(id);
        Ok(())
    }
    fn now(&self) -> String {
        self.clock.clone()
    }
    fn new_id(&mut self) -> String {
        self.sequence += 1;
        format!("{:016x}", self.sequence)
    }
}
fn store() -> ChatStore<MemoryStorage> {
    ChatStore::open(MemoryStorage::new()).unwrap()
}
fn message(role: &str, content: &str) -> ChatMessage {
    ChatMessage { role: role.into(), content: content.into(), ..Default::default() }
}

#[test]
fn chat_store_operations() {
    let mut store = store();
    let active = store.get_active_session().unwrap();
    assert!(!active.id.is_empty());
    let updated = store.append_message(&active.id, message("user", "Привіт, як справи?")).unwrap();
    assert_eq!(updated.messages.len(), 1);
    assert!(!updated.messages[0].id.is_empty());
    assert_eq!(updated.messages[0].created_at, "2026-12-26T12:00:00Z");
    let updated = store.append_message(&active.id, message("assistant", "Все чудово!")).unwrap();
    assert_eq!(updated.messages.len(), 2);
    store.update_title(&active.id, "Привітання").unwrap();
    let headers = store.list_headers().unwrap();
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].title, "Привітання");
    assert_eq!(headers[0].msg_count, 2);
    let second = store.create_session("Другий чат").unwrap();
    assert_ne!(second.id, active.id);
    assert_eq!(store.list_headers().unwrap().len(), 2);
    store.delete_session(&active.id).unwrap();
    assert_eq!(store.list_headers().unwrap().len(), 1);
    assert_eq!(store.active_id(), second.id);
    store.delete_session(&second.id).unwrap();
    assert_ne!(store.get_active_session().unwrap().id, second.id);
}

#[test]
fn chat_store_check_inactivity() {
    let mut store = store();
    let active = store.get_active_session().unwrap();
    store.append_message("", message("user", "Test")).unwrap();
    store.storage_mut().clock = "2026-12-26T12:30:00Z".into();
    assert_eq!(store.check_inactivity_and_rotate().unwrap().id, active.id);
    store.storage_mut().clock = "2026-12-26T13:01:00Z".into();
    let rotated = store.check_inactivity_and_rotate().unwrap();
    assert_ne!(rotated.id, active.id);
    assert!(rotated.messages.is_empty());
    store.storage_mut().clock = "2026-12-26T14:01:00Z".into();
    assert_eq!(store.check_inactivity_and_rotate().unwrap().id, rotated.id);
}

#[test]
fn favorite_persists_without_changing_activity() {
    let mut store = store();
    let older = store.append_message("", message("user", "Keep this message")).unwrap();
    store.storage_mut().clock = "2026-12-26T12:01:00Z".into();
    let newer = store.create_session("Newer chat").unwrap();
    store.set_favorite(&older.id, true).unwrap();
    assert_eq!(store.active_id(), newer.id);
    let mut reopened = ChatStore::open(store.into_storage()).unwrap();
    let headers = reopened.list_headers().unwrap();
    assert_eq!(headers.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), [newer.id.as_str(), older.id.as_str()]);
    assert!(!headers[0].favorite);
    assert!(headers[1].favorite);
    assert_eq!(headers[1].updated_at, older.updated_at);
    let saved = reopened.get_session(&older.id).unwrap();
    assert_eq!(saved.messages[0].content, "Keep this message");
    reopened.set_favorite(&older.id, false).unwrap();
    assert!(!reopened.get_session(&older.id).unwrap().favorite);
}

#[test]
fn rename_preserves_manual_title() {
    let mut store = store();
    let session = store.create_recording_session("Original recording", "recording-1").unwrap();
    assert!(store.rename_session(&session.id, " \t ").is_err());
    store.storage_mut().clock = "2026-12-26T12:01:00Z".into();
    store.rename_session(&session.id, "  Назва чату  ").unwrap();
    assert_eq!(store.get_session(&session.id).unwrap().updated_at, session.updated_at);
    let mut reopened = ChatStore::open(store.into_storage()).unwrap();
    reopened.update_title(&session.id, "Automatically generated").unwrap();
    let updated = reopened.update_recording(&session.id, "Retranscribed recording", "New transcript").unwrap();
    assert_eq!(updated.title, "Назва чату");
    assert!(updated.manual_title);
    assert_eq!(updated.messages[0].content, "New transcript");
}

#[test]
fn fallback_notice_serialization() {
    let mut store = store();
    let mut msg = message("assistant", "Привіт! Я працюю локально.");
    msg.kind = "text".into();
    msg.fallback_notice = "Модель Gemini недоступна. Відповідь згенеровано локальною моделлю Qwen 2.5.".into();
    let updated = store.append_message("", msg.clone()).unwrap();
    let loaded = store.get_session(&updated.id).unwrap();
    assert_eq!(loaded.messages[0].fallback_notice, msg.fallback_notice);
}

#[test]
fn recording_keeps_active_session_and_history() {
    let mut store = store();
    let before = store.active_id().to_owned();
    let recording = store.create_recording_session("Розмова", "20261113-170000-ab12").unwrap();
    assert_eq!(store.active_id(), before);
    let widget = &recording.messages[0];
    assert_eq!(widget.widget_type, "recording");
    assert_eq!(widget.widget_data["recording_id"], recording.recording_id);
    store.append_message(&recording.id, message("user", "Питання")).unwrap();
    let updated = store.update_recording(&recording.id, "Нова назва", "[00:00:01] Я: Так").unwrap();
    assert_eq!(updated.messages.len(), 2);
    assert_eq!(updated.messages[0].id, widget.id);
    assert_eq!(updated.messages[1].content, "Питання");
    let roundtrip: ChatSession = serde_json::from_slice(&serde_json::to_vec(&updated).unwrap()).unwrap();
    assert_eq!(roundtrip.recording_id, recording.recording_id);
    assert_eq!(
        store.list_headers().unwrap().iter().find(|h| h.id == recording.id).unwrap().recording_id,
        recording.recording_id
    );
    assert_eq!(store.active_id(), before);
}

#[test]
fn update_message_replaces_or_appends_without_switching_active() {
    let mut store = store();
    let first = store.append_message("", message("user", "old")).unwrap();
    let mut replacement = first.messages[0].clone();
    replacement.content = "edited".into();
    let second = store.create_session("other").unwrap();
    let updated = store.update_message(&first.id, replacement.clone()).unwrap();
    assert_eq!(updated.messages, [replacement]);
    let updated =
        store.update_message(&first.id, ChatMessage { id: "new".into(), ..message("assistant", "new") }).unwrap();
    assert_eq!(updated.messages.len(), 2);
    assert_eq!(store.active_id(), second.id);
    store.set_active_session(&first.id).unwrap();
    assert_eq!(store.active_id(), first.id);
}

#[test]
fn imports_go_document_losslessly_and_searches_unicode() {
    let bytes = include_bytes!("data/chat/go-session.json");
    let source: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    let session: ChatSession = serde_json::from_slice(bytes).unwrap();
    assert_eq!(serde_json::to_value(&session).unwrap(), source);
    assert_eq!(session.messages[2].extra["tool_result"]["ok"], true);
    let mut storage = MemoryStorage::new();
    storage.files.insert(session.id.clone(), bytes.to_vec());
    storage.files.insert("broken".into(), b"not JSON".to_vec());
    let store = ChatStore::open(storage).unwrap();
    assert_eq!(store.active_id(), session.id);
    for query in ["РОЗМОВА", "підсумуй", "document"] {
        assert_eq!(store.search(query).unwrap().len(), 1, "{query}");
    }
    assert!(store.search("absent").unwrap().is_empty());
    assert_eq!(store.list_headers().unwrap().len(), 1);
    let session: ChatSession = serde_json::from_str(r#"{"id":"old","messages":null}"#).unwrap();
    assert!(session.messages.is_empty());
}

#[test]
fn sorts_offset_and_fractional_timestamps_by_instant() {
    let mut storage = MemoryStorage::new();
    for (id, time) in [
        ("a", "2026-12-26T14:00:00+02:00"),
        ("b", "2026-12-26T12:00:00.000000001Z"),
        ("c", "2026-12-26T08:00:00-04:00"),
    ] {
        let session = ChatSession { id: id.into(), updated_at: time.into(), ..Default::default() };
        storage.files.insert(id.into(), serde_json::to_vec(&session).unwrap());
    }
    let store = ChatStore::open(storage).unwrap();
    assert_eq!(store.list_headers().unwrap().iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]);
    assert_eq!(timestamp_key("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(timestamp_key("2024-02-29T00:00:00Z"), timestamp_key("2024-02-29T02:00:00+02:00"));
    for bad in [
        "",
        "a",
        "2023-02-29T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-12-26T24:00:00Z",
        "2026-12-26T12:00:00+99:00",
        "2026-12-26T12:00:00.Z",
    ] {
        assert_eq!(timestamp_key(bad), None, "{bad}");
    }
}

#[test]
fn invalid_ids_and_failed_writes_do_not_corrupt_state() {
    let mut store = store();
    let id = store.active_id().to_owned();
    for bad in ["", ".", "..", "../outside", "a/b", "a\\b", "C:evil", "a\0b"] {
        assert!(store.get_session(bad).is_err());
        assert!(store.delete_session(bad).is_err());
    }
    store.storage_mut().fail_write = true;
    assert!(store.append_message(&id, message("user", "must not persist")).is_err());
    assert!(store.create_session("failed").is_err());
    assert_eq!(store.active_id(), id);
    assert!(store.get_session(&id).unwrap().messages.is_empty());
    store.storage_mut().fail_remove = true;
    assert!(store.delete_session(&id).is_err());
    assert_eq!(store.active_id(), id);
    store.storage_mut().fail_list = true;
    assert!(store.list_headers().is_err());
    let storage = MemoryStorage { fail_write: true, ..MemoryStorage::new() };
    assert!(ChatStore::open(storage).is_err());
}
