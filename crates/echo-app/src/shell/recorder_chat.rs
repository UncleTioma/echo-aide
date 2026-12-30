//! The chat of a recording ("Open in chat"): the transcript kept in a session linked to the
//! recording. Only the chat and `meta.json`'s link are written, never the recorded files.

use std::{io, path::Path};

use echo_core::chat::{ChatSession, ChatStore};
use echo_core::recordings::transcript_markdown;
use echo_voice::dictaphone::DictaphoneService;
use echo_voice::recorder::{Meta, Segment};

use super::chat::storage::DiskStorage;
use super::recordings::transcript_of;

/// Id of the chat on recording `id`, created on first use and brought up to date.
pub fn ensure(dir: &Path, service: &DictaphoneService, id: &str) -> io::Result<String> {
    let (meta, segments) = service.get(id).map_err(io::Error::other)?;
    let mut store = ChatStore::open(DiskStorage::new(dir)?)?;
    let linked = (!meta.chat_session_id.is_empty()).then(|| store.get_session(&meta.chat_session_id).ok()).flatten();
    let session = match linked {
        Some(session) => session,
        None => {
            let session = store.create_recording_session(&meta.title, id)?;
            service.set_chat_session(id, &session.id).map_err(io::Error::other)?;
            session
        }
    };
    refresh(&mut store, &session, &meta, &segments)?;
    Ok(session.id)
}

/// New text for an already linked chat (recognition finished). Nothing is created here.
pub fn update(dir: &Path, meta: &Meta, segments: &[Segment]) -> io::Result<()> {
    if meta.chat_session_id.is_empty() {
        return Ok(());
    }
    let mut store = ChatStore::open(DiskStorage::new(dir)?)?;
    match store.get_session(&meta.chat_session_id) {
        Ok(session) => refresh(&mut store, &session, meta, segments),
        // The chat was deleted.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Writes only real changes, so opening a chat does not move it up the history.
fn refresh(
    store: &mut ChatStore<DiskStorage>,
    session: &ChatSession,
    meta: &Meta,
    segments: &[Segment],
) -> io::Result<()> {
    // A failed recognition reports no segments; keep what the chat has.
    if segments.is_empty() {
        return Ok(());
    }
    let text = transcript_markdown(&transcript_of(meta, segments).2);
    let same = session.messages.iter().any(|m| m.widget_type == "recording" && m.content == text);
    if !same {
        store.update_recording(&session.id, &meta.title, &text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_voice::dictaphone::DictaphoneConfig;
    use echo_voice::recorder::Status;

    #[test]
    fn one_chat_per_recording_and_the_audio_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("echo-recchat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let id = "20260101-120000-abcd";
        let rec = dir.join("recordings").join(id);
        std::fs::create_dir_all(&rec).unwrap();
        let meta = Meta { id: id.into(), title: "Standup".into(), status: Status::Done, ..Meta::default() };
        std::fs::write(rec.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        let segments = [Segment { track: "mic".into(), start_ms: 1000, end_ms: 2000, text: "hello".into() }];
        std::fs::write(rec.join("transcript.json"), serde_json::to_vec(&segments).unwrap()).unwrap();
        std::fs::write(rec.join("mic.wav"), b"audio").unwrap();

        let service = DictaphoneService::new(DictaphoneConfig::new(dir.join("recordings")));
        let chat = ensure(&dir, &service, id).unwrap();
        assert_eq!(ensure(&dir, &service, id).unwrap(), chat);
        let store = ChatStore::open(DiskStorage::new(&dir).unwrap()).unwrap();
        let session = store.get_session(&chat).unwrap();
        assert_eq!((session.recording_id.as_str(), session.title.as_str()), (id, "Standup"));
        assert!(session.messages.iter().any(|m| m.widget_type == "recording" && m.content.contains("hello")));
        assert_eq!(service.get(id).unwrap().0.chat_session_id, chat);
        assert_eq!(std::fs::read(rec.join("mic.wav")).unwrap(), b"audio");
        assert!(ensure(&dir, &service, "20260101-120000-ffff").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
