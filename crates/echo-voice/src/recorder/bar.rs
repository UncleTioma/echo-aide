use super::service::RecorderService;
use super::types::{Meta, Status, Track};

impl RecorderService {
    /// Returns metadata already in memory without touching recording files.
    /// When several final jobs run, the bar follows the oldest until it finishes.
    pub fn bar_snapshot(&self) -> (Option<Meta>, Option<Vec<Track>>) {
        let state = self.lock_state();
        let mut final_meta: Option<Meta> = None;
        for m in state.finals.values() {
            if m.status == Status::Transcribing {
                let replace = match &final_meta {
                    None => true,
                    Some(cur) => {
                        m.started_at < cur.started_at || (m.started_at == cur.started_at && m.id < cur.id)
                    }
                };
                if replace {
                    final_meta = Some(m.clone());
                }
            }
        }
        let tracks = state.active.as_ref().map(|r| r.meta.tracks.clone());
        (final_meta, tracks)
    }
}
