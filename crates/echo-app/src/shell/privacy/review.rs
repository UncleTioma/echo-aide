//! Requests waiting for the user's yes or no. The asking thread is suspended here; the
//! preview window shows the oldest one. The window never supplies replacement text.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    time::Duration,
};

use echo_brain::http::CancelToken;
use echo_platform::uiloop::{self, Event};

pub enum Answer {
    Send,
    Cancel,
    AddWord(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub id: u64,
    /// Grows with every change, so the window redraws only then.
    pub version: u64,
    pub text: String,
    pub warning: String,
    pub error: String,
}

#[derive(Default)]
struct State {
    next: u64,
    pending: VecDeque<(View, Sender<Answer>)>,
    /// The last approved text of each recording: the same text is not asked about twice.
    approved: HashMap<String, String>,
}

#[derive(Default)]
pub struct Desk {
    state: Mutex<State>,
}

/// Removes the request however the asking thread leaves.
struct Ticket<'a>(&'a Desk, u64);

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.0.lock().pending.retain(|(v, _)| v.id != self.1);
        wake();
    }
}

fn wake() {
    uiloop::post(Event::DialogInput);
}

impl Desk {
    pub fn global() -> Arc<Desk> {
        static DESK: OnceLock<Arc<Desk>> = OnceLock::new();
        DESK.get_or_init(Arc::default).clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for the user. `add` redacts one more word and returns the new text. True: send.
    pub fn review(
        &self,
        scope: &str,
        mut text: String,
        warning: &str,
        cancel: &CancelToken,
        add: &mut dyn FnMut(&str) -> Result<String, String>,
    ) -> bool {
        let (tx, rx) = mpsc::channel();
        let id = {
            let mut state = self.lock();
            if state.approved.get(scope) == Some(&text) {
                return true;
            }
            state.next += 1;
            let view = View { id: state.next, text: text.clone(), warning: warning.into(), ..View::default() };
            state.pending.push_back((view, tx));
            state.next
        };
        let _ticket = Ticket(self, id);
        wake();
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Answer::Send) => {
                    self.lock().approved.insert(scope.into(), text);
                    return true;
                }
                Ok(Answer::Cancel) | Err(RecvTimeoutError::Disconnected) => return false,
                Ok(Answer::AddWord(word)) => {
                    let added = add(&word);
                    if let Some((view, _)) = self.lock().pending.iter_mut().find(|(v, _)| v.id == id) {
                        view.version += 1;
                        match added {
                            Ok(new) => {
                                text = new.clone();
                                (view.text, view.error) = (new, String::new());
                            }
                            Err(e) => view.error = e,
                        }
                    }
                    wake();
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// The oldest waiting request.
    pub fn current(&self) -> Option<View> {
        self.lock().pending.front().map(|(v, _)| v.clone())
    }

    /// Request `id`, while it still waits.
    pub fn view(&self, id: u64) -> Option<View> {
        self.lock().pending.iter().find(|(v, _)| v.id == id).map(|(v, _)| v.clone())
    }

    pub fn answer(&self, id: u64, answer: Answer) {
        let mut state = self.lock();
        let Some(at) = state.pending.iter().position(|(v, _)| v.id == id) else { return };
        let done = !matches!(answer, Answer::AddWord(_));
        let _ = state.pending[at].1.send(answer);
        // A decision is final: the request leaves the queue at once.
        if done {
            state.pending.remove(at);
        }
    }
}
