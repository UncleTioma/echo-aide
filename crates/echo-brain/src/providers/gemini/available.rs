//! Which Gemini models really answer with this key (port of `AvailableModels`). Every check is a
//! tiny paid request, so it runs only when the user opens the model menu, and the result stays
//! until they ask for a new check.
//!
//! A check has its own thread and one deadline. Whoever asks meanwhile joins it, so two menus
//! never probe twice, and hears of the models as they answer.

use std::collections::{hash_map::DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc::{channel, RecvTimeoutError, Sender},
    Arc, Condvar, Mutex, MutexGuard, OnceLock,
};
use std::time::{Duration, Instant};

use echo_core::i18n::tr;
use serde_json::json;

use super::{GeminiProvider, ModelInfo, ProviderError};
use crate::http::{CancelToken, HttpClient, HttpConfig, HttpError};

const AT_ONCE: usize = 8;
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// The whole check, the model list included.
const CHECK_LIMIT: Duration = Duration::from_secs(15);
/// The most the model list may take of it.
const LIST_LIMIT: Duration = Duration::from_secs(10);
/// How often probes that hold up the queue are looked for, during a check.
const LOOK: Duration = Duration::from_millis(100);
const PROBE_TTL: Duration = Duration::from_secs(5 * 60);
const LIST_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Probe {
    Ok,
    /// Quota, not found, overloaded, refused: the model would fail in the chat too.
    Refused,
    /// Silent for the whole [`PROBE_TIMEOUT`].
    TimedOut,
    /// Cut short by the check, or never asked: says nothing about the model.
    Unchecked,
    /// Nothing reached Google: says nothing about the model.
    Unreached,
}

type Outcome = Result<Vec<ModelInfo>, ProviderError>;

#[derive(Default)]
struct Known {
    listed: Option<(Instant, Vec<ModelInfo>)>,
    probes: HashMap<String, (Instant, Probe)>,
    /// The last finished check; no expiry.
    available: Option<Vec<ModelInfo>>,
    running: Option<Arc<Check>>,
}

/// By server and key. Never held during a request.
static KNOWN: OnceLock<Mutex<HashMap<u64, Known>>> = OnceLock::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_known<R>(server: u64, work: impl FnOnce(&mut Known) -> R) -> R {
    work(lock(KNOWN.get_or_init(Mutex::default)).entry(server).or_default())
}

#[derive(Default)]
struct Progress {
    models: Vec<ModelInfo>,
    /// One per model.
    answers: Vec<Option<Probe>>,
    done: Option<Outcome>,
}

/// One running check, shared by everybody who waits for it.
struct Check {
    server: u64,
    started: Instant,
    progress: Mutex<Progress>,
    changed: Condvar,
}

impl Check {
    fn update(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut lock(&self.progress));
        self.changed.notify_all();
    }

    /// The end, for everybody. The first call counts.
    fn finish(&self, outcome: Outcome) {
        with_known(self.server, |k| {
            k.running.take_if(|r| std::ptr::eq(Arc::as_ptr(r), self));
        });
        self.update(|p| {
            p.done.get_or_insert(outcome);
        });
    }

    /// Reports the models that answered, in the order of the list, and `current` until it is
    /// known not to work. Returns the outcome.
    fn wait(&self, current: &str, partial: &mut dyn FnMut(Vec<ModelInfo>)) -> Outcome {
        let mut told = 0;
        let mut progress = lock(&self.progress);
        loop {
            if let Some(done) = &progress.done {
                return done.clone();
            }
            let ready: Vec<ModelInfo> = progress
                .models
                .iter()
                .zip(&progress.answers)
                .filter(|(m, a)| {
                    **a == Some(Probe::Ok) || (matches!(a, None | Some(Probe::Unchecked)) && m.id == current)
                })
                .map(|(m, _)| m.clone())
                .collect();
            let answered = progress.answers.iter().flatten().count() + usize::from(!progress.models.is_empty());
            if answered != told {
                told = answered;
                if !ready.is_empty() {
                    drop(progress);
                    partial(ready);
                    progress = lock(&self.progress);
                    continue;
                }
            }
            // The check keeps the limit itself; this is for one that cannot.
            let left = (CHECK_LIMIT + Duration::from_secs(1)).saturating_sub(self.started.elapsed());
            if left.is_zero() {
                return Err(ProviderError::Timeout);
            }
            progress = self.changed.wait_timeout(progress, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// Ends the check even when its thread panics.
struct Ending(Arc<Check>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.finish(Err(ProviderError::Unavailable(tr("The model check stopped. Try again").into())));
    }
}

/// Models to offer, the unchecked ones last. `Err` when Google answered and no model works.
fn choose(models: Vec<ModelInfo>, probes: &[Probe]) -> Outcome {
    // Not one answer: the network is down, not the models.
    if !probes.iter().any(|p| matches!(p, Probe::Ok | Probe::Refused)) {
        return Ok(models);
    }
    let mut kept = Vec::new();
    let mut unchecked = Vec::new();
    for (model, probe) in models.into_iter().zip(probes) {
        match probe {
            Probe::Ok | Probe::Unreached => kept.push(model),
            Probe::Unchecked => unchecked.push(model),
            Probe::Refused | Probe::TimedOut => {}
        }
    }
    kept.append(&mut unchecked);
    if kept.is_empty() {
        return Err(ProviderError::Unavailable(tr("No Gemini model answers now: quota, network or key").into()));
    }
    Ok(kept)
}

/// How long a probe may take while `queued` models wait for a place: its share of the time left.
/// Without a queue only the request's own limit counts.
fn share(left: Duration, queued: usize) -> Option<Duration> {
    (queued > 0).then(|| left / (queued.div_ceil(AT_ONCE) as u32 + 1))
}

enum Report {
    Began(usize, CancelToken),
    Answered(usize, Probe),
}

impl GeminiProvider {
    pub(super) fn check_models(
        &self,
        refresh: bool,
        current: &str,
        partial: &mut dyn FnMut(Vec<ModelInfo>),
    ) -> Outcome {
        let mut hasher = DefaultHasher::new();
        (&self.base, self.key.expose()).hash(&mut hasher);
        let server = hasher.finish();
        let mut begun = None;
        let joined = with_known(server, |known| {
            if let Some(check) = &known.running {
                return Ok(check.clone());
            }
            if refresh {
                known.listed = None;
                known.probes.clear();
            } else if let Some(list) = &known.available {
                return Err(list.clone());
            }
            let (progress, changed) = Default::default();
            let check = Arc::new(Check { server, started: Instant::now(), progress, changed });
            known.running = Some(check.clone());
            begun = Some(Ending(check.clone()));
            Ok(check)
        });
        let check = match joined {
            Ok(check) => check,
            Err(list) => return Ok(list),
        };
        if let Some(ending) = begun {
            let me = self.clone();
            // Not started: the closure is dropped, and `Ending` with it.
            let _ = std::thread::Builder::new().name("echo-gemini-check".into()).spawn(move || {
                let outcome = me.run(&ending.0);
                ending.0.finish(outcome);
            });
        }
        check.wait(current, partial)
    }

    fn run(&self, check: &Check) -> Outcome {
        let deadline = check.started + CHECK_LIMIT;
        let listed = with_known(check.server, |k| k.listed.clone().filter(|(at, _)| at.elapsed() < LIST_TTL));
        let models = match listed {
            Some((_, list)) => list,
            None => match self.fetch_models(LIST_LIMIT) {
                Ok(list) => {
                    with_known(check.server, |k| k.listed = Some((Instant::now(), list.clone())));
                    list
                }
                Err(e) => {
                    echo_platform::info!(
                        "gemini check: no model list after {:.1} s",
                        check.started.elapsed().as_secs_f32()
                    );
                    let offline = matches!(e, ProviderError::Network(_) | ProviderError::Timeout);
                    // Offline: the last check is better than nothing.
                    return with_known(check.server, |k| k.available.clone()).filter(|_| offline).ok_or(e);
                }
            },
        };
        let probes = self.probe_all(&models, check, deadline);
        let count = |p| probes.iter().filter(|x| **x == p).count();
        echo_platform::info!(
            "gemini check: {} models, {} ok, {} refused, {} timed out, {} unchecked, {} unreached, {:.1} s",
            models.len(),
            count(Probe::Ok),
            count(Probe::Refused),
            count(Probe::TimedOut),
            count(Probe::Unchecked),
            count(Probe::Unreached),
            check.started.elapsed().as_secs_f32()
        );
        let answered = probes.contains(&Probe::Ok);
        if !answered && !probes.contains(&Probe::Refused) {
            if let Some(list) = with_known(check.server, |k| k.available.clone()) {
                return Ok(list);
            }
        }
        let list = choose(models, &probes)?;
        if answered {
            with_known(check.server, |k| k.available = Some(list.clone()));
        }
        Ok(list)
    }

    /// Asks every model once, [`AT_ONCE`] at a time. Silent ones give way while others wait for a
    /// place, and what has no answer at `deadline` stays unchecked.
    fn probe_all(&self, models: &[ModelInfo], check: &Check, deadline: Instant) -> Vec<Probe> {
        let mut answers: Vec<Option<Probe>> = with_known(check.server, |k| {
            k.probes.retain(|_, (at, _)| at.elapsed() < PROBE_TTL);
            models.iter().map(|m| k.probes.get(&m.id).map(|(_, p)| *p)).collect()
        });
        check.update(|p| (p.models, p.answers) = (models.to_vec(), answers.clone()));
        let todo: Vec<(usize, String)> =
            models.iter().enumerate().filter(|(i, _)| answers[*i].is_none()).map(|(i, m)| (i, m.id.clone())).collect();
        let (total, workers) = (todo.len(), AT_ONCE.min(todo.len()));
        let (queue, (tx, rx)) = (Arc::new((AtomicUsize::new(0), todo)), channel());
        for _ in 0..workers {
            let (me, queue, tx) = (self.clone(), queue.clone(), tx.clone());
            // Not joined: a stuck connection must not hold the result.
            let _ = std::thread::Builder::new()
                .name("echo-gemini-probe".into())
                .spawn(move || me.probe_worker(&queue, &tx));
        }
        drop(tx);
        let mut running: HashMap<usize, (Instant, CancelToken)> = HashMap::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left.min(LOOK)) {
                Ok(Report::Began(i, token)) => {
                    running.insert(i, (Instant::now(), token));
                }
                Ok(Report::Answered(i, probe)) => {
                    // One that gave way is already out of `running`.
                    if running.remove(&i).is_some() {
                        answers[i] = Some(probe);
                        check.update(|p| p.answers[i] = Some(probe));
                        // Network trouble is not remembered.
                        if matches!(probe, Probe::Ok | Probe::Refused) {
                            let id = models[i].id.clone();
                            with_known(check.server, |k| k.probes.insert(id, (Instant::now(), probe)));
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let queued = total.saturating_sub(queue.0.load(Ordering::Relaxed));
            let Some(most) = share(left, queued) else { continue };
            running.retain(|i, (since, token)| {
                let stays = since.elapsed() < most;
                if !stays {
                    token.cancel();
                    answers[*i] = Some(Probe::Unchecked);
                    check.update(|p| p.answers[*i] = Some(Probe::Unchecked));
                }
                stays
            });
        }
        // Nobody asks for one more model.
        queue.0.store(total, Ordering::Relaxed);
        running.values().for_each(|(_, token)| token.cancel());
        answers.into_iter().map(|a| a.unwrap_or(Probe::Unchecked)).collect()
    }

    /// Takes models from the queue over one connection, new only after a cancelled probe.
    fn probe_worker(&self, queue: &(AtomicUsize, Vec<(usize, String)>), tx: &Sender<Report>) {
        let http = HttpConfig { total_timeout: Some(PROBE_TIMEOUT), ..self.http.clone() };
        let mut client = HttpClient::new(&http);
        while let Some((i, id)) = queue.1.get(queue.0.fetch_add(1, Ordering::Relaxed)) {
            if client.cancel_token().is_cancelled() {
                client = HttpClient::new(&http);
            }
            // The check is over when nobody listens.
            if tx.send(Report::Began(*i, client.cancel_token())).is_err() {
                return;
            }
            let answer = self.probe(&client, id);
            let probe = match &answer {
                Ok(_) => Probe::Ok,
                Err(HttpError::Timeout) => Probe::TimedOut,
                Err(HttpError::Network(_) | HttpError::Cancelled) => Probe::Unreached,
                Err(HttpError::Status { .. } | HttpError::Protocol(_)) => Probe::Refused,
            };
            if tx.send(Report::Answered(*i, probe)).is_err() {
                return;
            }
            // Read to its end, the connection serves the next model.
            if let Ok(body) = answer {
                let _ = std::io::copy(&mut body.take(64 * 1024), &mut std::io::sink());
            }
        }
    }

    /// Like a real request (system text and a function), but one token of answer.
    fn probe(&self, client: &HttpClient, id: &str) -> Result<Box<dyn Read + Send>, HttpError> {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
            return Err(HttpError::Protocol("bad model id".into()));
        }
        let body = json!({
            "systemInstruction": {"parts": [{"text": "Відповідай коротко."}]},
            "contents": [{"role": "user", "parts": [{"text": "ok"}]}],
            "tools": [{"functionDeclarations": [{"name": "ping", "description": "Службова перевірка доступності"}]}],
            "generationConfig": {"maxOutputTokens": 1},
        });
        let headers = [("x-goog-api-key", self.key.expose())];
        client.post_json_stream(&format!("{}/models/{id}:generateContent", self.base), &headers, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(probes: &[Probe]) -> Result<Vec<String>, ProviderError> {
        let model = |i: usize| ModelInfo {
            id: i.to_string(),
            display_name: i.to_string(),
            input_token_limit: None,
            output_token_limit: None,
        };
        let models = (0..probes.len()).map(model).collect();
        choose(models, probes).map(|list| list.into_iter().map(|m| m.id).collect())
    }

    #[test]
    fn only_an_answer_from_google_hides_a_model() {
        use Probe::*;
        assert_eq!(pick(&[Ok, Refused, TimedOut, Unreached]).unwrap(), ["0", "3"]);
        assert_eq!(pick(&[TimedOut, Unreached]).unwrap(), ["0", "1"], "offline");
        assert!(matches!(pick(&[Refused, TimedOut]), Err(ProviderError::Unavailable(_))));
        assert!(pick(&[]).unwrap().is_empty());
        // Cut short by us: kept, after the ones that answered.
        assert_eq!(pick(&[Unchecked, Ok, Refused, Unchecked, TimedOut, Ok]).unwrap(), ["1", "5", "0", "3"]);
        assert_eq!(pick(&[Refused, Unchecked, TimedOut]).unwrap(), ["1"]);
        assert_eq!(pick(&[TimedOut, Unchecked]).unwrap(), ["0", "1"], "not an answer from Google");
    }
}
