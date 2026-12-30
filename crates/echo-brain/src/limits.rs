//! Which providers have run out of their limit, from the answers to real requests. In memory only.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::providers::ProviderError;
use crate::stream::StreamEvent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    /// When to try again; `None` when the provider did not say.
    pub until: Option<Instant>,
}

static LIMITS: Mutex<Option<HashMap<String, Limit>>> = Mutex::new(None);

fn limits() -> MutexGuard<'static, Option<HashMap<String, Limit>>> {
    LIMITS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Every event of a chat stream passes here: an exhausted limit is kept, an answer clears it.
pub(crate) fn note(provider: &str, event: &StreamEvent) {
    match event {
        StreamEvent::Done { .. } => clear(provider),
        StreamEvent::Error(e) => {
            if let ProviderError::RateLimited { retry_after, message, .. } = ProviderError::from_http(e) {
                // The provider is busy for everybody; the user's limit is whole.
                if !message.to_lowercase().contains("overloaded") {
                    set(provider, retry_after);
                }
            }
        }
        _ => {}
    }
}

/// `after`: the wait the provider asked for.
pub fn set(provider: &str, after: Option<Duration>) {
    let until = after.and_then(|d| Instant::now().checked_add(d));
    limits().get_or_insert_default().insert(provider.into(), Limit { until });
}

/// Another key or address, or an answer: what was known is out of date.
pub fn clear(provider: &str) {
    if let Some(all) = limits().as_mut() {
        all.remove(provider);
    }
}

/// The limit that is exhausted at `now`.
pub fn get(provider: &str, now: Instant) -> Option<Limit> {
    limits().as_ref()?.get(provider).copied().filter(|l| l.until.is_none_or(|t| t > now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpError;

    fn error(status: u16, body: &str, retry_after: Option<u64>) -> StreamEvent {
        StreamEvent::Error(HttpError::Status { status, body: body.into(), retry_after })
    }

    #[test]
    fn a_limit_lasts_for_the_time_the_provider_named() {
        note("limits-a", &error(429, "{}", Some(30)));
        let now = Instant::now();
        let until = get("limits-a", now).unwrap().until.unwrap();
        assert!(until > now + Duration::from_secs(28) && until <= now + Duration::from_secs(30));
        assert_eq!(get("limits-a", now + Duration::from_secs(31)), None);
        assert_eq!(get("limits-b", now), None, "another provider is not touched");
    }

    #[test]
    fn an_answer_clears_it_and_other_failures_leave_it() {
        note("limits-c", &error(429, "{}", None));
        note("limits-c", &error(500, "{}", None));
        note("limits-c", &StreamEvent::Delta("part".into()));
        assert_eq!(get("limits-c", Instant::now()), Some(Limit { until: None }));
        note("limits-c", &StreamEvent::Done { usage: None });
        assert_eq!(get("limits-c", Instant::now()), None);
    }

    #[test]
    fn only_a_limit_counts() {
        note("limits-d", &error(401, "{}", None));
        note("limits-d", &error(529, "overloaded", None));
        note("limits-d", &StreamEvent::Error(HttpError::Protocol("overloaded_error: Overloaded".into())));
        note("limits-d", &StreamEvent::Error(HttpError::Timeout));
        assert_eq!(get("limits-d", Instant::now()), None);
        // A wait no clock can hold is as good as none.
        note("limits-d", &error(429, "{}", Some(u64::MAX)));
        assert_eq!(get("limits-d", Instant::now()), Some(Limit { until: None }));
    }
}
