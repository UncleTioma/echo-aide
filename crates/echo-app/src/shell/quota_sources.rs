//! The bar's and `/quota`'s readings, all from files of this PC: Claude from what Claude Code tells
//! Echo's status line mode, ChatGPT from the Codex logs. Cached for a minute.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use echo_brain::quota::{
    // antigravity::AntigravityQuotaProvider,
    cache::QuotaCache,
    claude::ClaudeQuotaProvider,
    codex::CodexQuotaProvider,
    QuotaEnv,
    QuotaProvider,
    Snapshot,
};
use echo_core::{
    paths,
    quota_view::{Quota, Window},
};

/// `config` is Claude Code's settings folder, `data` Echo's own.
pub fn cache(env: QuotaEnv, config: Option<PathBuf>, data: Option<PathBuf>) -> Arc<QuotaCache> {
    let (now_unix, lang) = (env.now_unix.clone(), env.lang.clone());
    let claude = ClaudeQuotaProvider { config, data, now_unix: now_unix.clone(), lang: lang.clone() };
    let providers: [(&str, Arc<dyn QuotaProvider>); 2] = [
        ("claude", Arc::new(claude)),
        ("chatgpt", Arc::new(CodexQuotaProvider::new(env))),
        // off: uses an internal interface of another program
        // ("gemini", Arc::new(AntigravityQuotaProvider::new(env))),
    ];
    let providers = providers.into_iter().map(|(id, p)| (id.to_string(), p)).collect::<BTreeMap<_, _>>();
    Arc::new(QuotaCache::new(providers, now_unix, &lang))
}

static SHARED: Mutex<Option<(String, Arc<QuotaCache>)>> = Mutex::new(None);

/// One cache for the process, so rebuilding the bar's sources does not ask again.
/// The window names are in `lang`, so a language change starts over.
pub fn shared(lang: &str) -> Arc<QuotaCache> {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, cache)) = shared.as_ref().filter(|s| s.0 == lang) {
        return cache.clone();
    }
    let env = QuotaEnv { lang: lang.into(), ..QuotaEnv::default() };
    let cache = cache(env, echo_platform::claude_status::config_dir(), paths::data_dir_from_env());
    *shared = Some((lang.to_string(), cache.clone()));
    cache
}

/// Claude's limits were connected or disconnected: the next reading is a new one.
pub fn forget() {
    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn view(s: Snapshot) -> Quota {
    let windows = s.windows.into_iter();
    Quota {
        available: s.available,
        plan: s.plan,
        windows: windows
            .map(|w| Window {
                id: w.id,
                label: w.label,
                remaining: w.remaining_pct,
                resets_at: w.resets_at_unix,
                minutes: w.minutes.unwrap_or(0),
            })
            .collect(),
        updated_at: s.updated_at_unix,
        error: s.error,
    }
}
