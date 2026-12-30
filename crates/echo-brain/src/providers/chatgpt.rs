//! ChatGPT sign-in (subscription): OAuth PKCE over a loopback callback, ID token
//! verification, refresh and sign-out. Tokens stay in the Windows credential store.

mod callback;
mod idtoken;
mod oauth;
mod pkce;
mod provider;
mod store;
#[cfg(test)]
mod tests;

use std::net::TcpListener;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use echo_core::i18n::tr;
use serde_json::Value;

use super::call::Secret;
use super::error::ProviderError;
use super::types::ModelInfo;
use crate::http::{CancelToken, HttpClient, HttpConfig};
use idtoken::{verify_id_token, Expected, JwksCache};
use oauth::{
    build_authorize_url, exchange_code, has_scope, refresh_token_call, revoke_token, split_scopes, validate_callback,
    AuthorizeParams, DEFAULT_AUTHORIZE_ENDPOINT, DEFAULT_ISSUER, DEFAULT_JWKS_ENDPOINT, DEFAULT_OIDC_CONFIG_ENDPOINT,
    DEFAULT_TOKEN_ENDPOINT,
};
use pkce::{new_pkce, new_uuid_urn, random_token};
pub use provider::{parse_models, pick_default_model, plan_problem, ChatGptProvider, PlanProblem};
#[cfg(windows)]
pub use store::{CredentialHostStore, CredentialTokenStore};
pub use store::{HostRecord, HostStore, MemoryHostStore, MemoryTokenStore, TokenRecord, TokenStore};

pub const TOKEN_ENDPOINT: &str = DEFAULT_TOKEN_ENDPOINT;
pub const API_BASE: &str = oauth::DEFAULT_API_BASE;
pub const RESOURCE: &str = oauth::DEFAULT_RESOURCE;
pub const REQUIRED_SCOPE: &str = oauth::REQUIRED_SCOPE;

const REFRESH_MARGIN_SECS: i64 = 120;
const MODELS_TTL_SECS: i64 = 600;
/// OpenAI's page with what is left of the plan.
pub const USAGE_URL: &str = "https://chatgpt.com/settings/usage";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatGptStatus {
    pub signed_in: bool,
    pub plan_enabled: bool,
    pub email: String,
    pub needs_reauth: bool,
    pub signing_in: bool,
    pub last_error: String,
    /// A sign-in of this run turned plan use on; it was off before.
    pub just_enabled: bool,
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub type ChangeCallback = Arc<dyn Fn(ChatGptStatus) + Send + Sync>;

#[derive(Default)]
struct AuthState {
    host: HostRecord,
    tokens: Option<TokenRecord>,
    /// The token store has been read.
    loaded: bool,
    signing_in: bool,
    needs_reauth: bool,
    last_error: String,
    just_enabled: bool,
    sign_in_cancel: Option<CancelToken>,
    on_change: Option<ChangeCallback>,
    models: Vec<ModelInfo>,
    models_at: i64,
}

impl AuthState {
    fn status(&self) -> ChatGptStatus {
        let mut st = ChatGptStatus {
            needs_reauth: self.needs_reauth,
            signing_in: self.signing_in,
            last_error: self.last_error.clone(),
            just_enabled: self.just_enabled,
            ..Default::default()
        };
        if let Some(tok) = &self.tokens {
            st.signed_in = true;
            st.plan_enabled = tok.has_scope(REQUIRED_SCOPE);
            st.email = tok.email.clone();
        }
        st
    }

    fn forget_models(&mut self) {
        self.models.clear();
        self.models_at = 0;
    }
}

/// What one sign-in starts from.
struct SignInStart {
    host: HostRecord,
    login_hint: String,
    id_token_hint: String,
    prev_subject: String,
    cancel: CancelToken,
}

pub struct ChatGptAuth {
    store: Arc<dyn TokenStore>,
    host_store: Arc<dyn HostStore>,
    jwks: JwksCache,
    issuer: String,
    authorize_endpoint: String,
    token_endpoint: String,
    jwks_endpoint: String,
    oidc_config_endpoint: String,
    api_base: String,
    resource: String,
    primary_listen_addr: String,
    sign_in_timeout: Duration,
    http: HttpConfig,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    state: Mutex<AuthState>,
    /// Held by whoever writes the tokens: refresh, the end of a sign-in, sign-out.
    write_lock: Mutex<()>,
}

impl ChatGptAuth {
    /// Reads nothing until first use.
    pub fn new(store: Arc<dyn TokenStore>) -> Self {
        Self {
            store,
            host_store: Arc::new(MemoryHostStore::default()),
            jwks: JwksCache::default(),
            issuer: DEFAULT_ISSUER.to_string(),
            authorize_endpoint: DEFAULT_AUTHORIZE_ENDPOINT.to_string(),
            token_endpoint: DEFAULT_TOKEN_ENDPOINT.to_string(),
            jwks_endpoint: DEFAULT_JWKS_ENDPOINT.to_string(),
            oidc_config_endpoint: DEFAULT_OIDC_CONFIG_ENDPOINT.to_string(),
            api_base: API_BASE.to_string(),
            resource: RESOURCE.to_string(),
            primary_listen_addr: "127.0.0.1:1455".to_string(),
            sign_in_timeout: Duration::from_secs(300),
            http: HttpConfig { total_timeout: Some(Duration::from_secs(30)), ..HttpConfig::default() },
            now: Arc::new(unix_now),
            state: Mutex::new(AuthState::default()),
            write_lock: Mutex::new(()),
        }
    }

    #[cfg(windows)]
    pub fn system() -> Arc<Self> {
        Arc::new(Self::new(Arc::new(CredentialTokenStore)).with_host_store(Arc::new(CredentialHostStore)))
    }

    pub fn with_host_store(mut self, host_store: Arc<dyn HostStore>) -> Self {
        self.host_store = host_store;
        self
    }

    pub fn with_token_endpoint(mut self, url: &str) -> Self {
        self.token_endpoint = url.to_string();
        self
    }

    pub fn with_clock(mut self, now: fn() -> i64) -> Self {
        self.now = Arc::new(now);
        self
    }

    pub fn set_clock(&mut self, now: Arc<dyn Fn() -> i64 + Send + Sync>) {
        self.now = now;
    }

    pub fn with_endpoints(
        mut self,
        issuer: &str,
        authorize: &str,
        token: &str,
        jwks: &str,
        oidc_config: &str,
        api_base: &str,
    ) -> Self {
        self.issuer = issuer.to_string();
        self.authorize_endpoint = authorize.to_string();
        self.token_endpoint = token.to_string();
        self.jwks_endpoint = jwks.to_string();
        self.oidc_config_endpoint = oidc_config.to_string();
        self.api_base = api_base.to_string();
        self
    }

    /// Always a loopback address: the callback must not be reachable from the network.
    pub fn with_primary_listen_port(mut self, port: u16) -> Self {
        self.primary_listen_addr = format!("127.0.0.1:{port}");
        self
    }

    pub fn with_sign_in_timeout(mut self, timeout: Duration) -> Self {
        self.sign_in_timeout = timeout;
        self
    }

    pub fn set_on_change(&self, cb: Option<ChangeCallback>) {
        self.lock().on_change = cb;
    }

    fn lock(&self) -> MutexGuard<'_, AuthState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_guard(&self) -> MutexGuard<'_, ()> {
        self.write_lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state with the stored sign-in read into it, once.
    fn loaded(&self) -> Result<MutexGuard<'_, AuthState>, ProviderError> {
        let mut st = self.lock();
        if !st.loaded {
            st.tokens = self.store.load().map_err(store_error)?;
            st.loaded = true;
        }
        Ok(st)
    }

    pub fn status(&self) -> ChatGptStatus {
        match self.loaded() {
            Ok(st) => st.status(),
            Err(_) => self.lock().status(),
        }
    }

    fn emit(&self, status: ChatGptStatus) {
        let cb = self.lock().on_change.clone();
        if let Some(cb) = cb {
            cb(status);
        }
    }

    /// Waits for the loopback callback after `open_url` has shown the authorize page.
    /// Blocks: call from a worker. This crate never opens a browser itself.
    pub fn sign_in_with<F>(&self, open_url: F) -> Result<ChatGptStatus, ProviderError>
    where
        F: FnOnce(&str) -> Result<(), String>,
    {
        let start = self.begin_sign_in()?;
        self.emit(self.status());
        let result = self.run_sign_in(start, open_url);
        let status = {
            let mut st = self.lock();
            st.signing_in = false;
            st.sign_in_cancel = None;
            st.last_error = match &result {
                Ok(()) | Err(ProviderError::Cancelled) => String::new(),
                Err(ProviderError::Timeout) => tr("Sign-in timed out").into(),
                Err(ProviderError::Auth(m) | ProviderError::Unavailable(m)) => m.clone(),
                Err(e) => e.to_string(),
            };
            st.status()
        };
        self.emit(status.clone());
        result.map(|()| status)
    }

    fn begin_sign_in(&self) -> Result<SignInStart, ProviderError> {
        // A broken store must not block signing in again.
        drop(self.loaded());
        let mut st = self.lock();
        if st.signing_in {
            return Err(ProviderError::Unavailable(tr("Sign-in already in progress").into()));
        }
        if st.host.ext_agent_host_id.is_empty() {
            if let Ok(Some(host)) = self.host_store.load_host() {
                st.host = host.sanitized();
            }
        }
        if st.host.ext_agent_host_id.is_empty() {
            let id = new_uuid_urn().map_err(ProviderError::Unavailable)?;
            let host = HostRecord { ext_agent_host_id: id, client_id: String::new() };
            self.host_store.save_host(&host).map_err(store_error)?;
            st.host = host;
        }
        let (login_hint, id_token_hint, prev_subject) = st
            .tokens
            .as_ref()
            .map_or_else(Default::default, |t| (t.email.clone(), t.id_token.clone(), t.subject.clone()));
        let cancel = CancelToken::new();
        st.signing_in = true;
        st.last_error.clear();
        st.sign_in_cancel = Some(cancel.clone());
        Ok(SignInStart { host: st.host.clone(), login_hint, id_token_hint, prev_subject, cancel })
    }

    fn listen(&self, first_registration: bool) -> Result<TcpListener, ProviderError> {
        match TcpListener::bind(&self.primary_listen_addr) {
            Ok(listener) => Ok(listener),
            Err(_) if first_registration => Err(ProviderError::Unavailable(
                tr("Port 1455 is busy (another Codex sign-in may be running). Close it and try again.").into(),
            )),
            Err(_) => TcpListener::bind("127.0.0.1:0").map_err(|e| ProviderError::Network(e.to_string())),
        }
    }

    fn run_sign_in<F>(&self, start: SignInStart, open_url: F) -> Result<(), ProviderError>
    where
        F: FnOnce(&str) -> Result<(), String>,
    {
        let SignInStart { mut host, login_hint, id_token_hint, prev_subject, cancel } = start;
        let first_registration = host.client_id.is_empty();
        let listener = self.listen(first_registration)?;
        let port = listener.local_addr().map_err(|e| ProviderError::Network(e.to_string()))?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}/auth/callback");
        let (verifier, challenge) = new_pkce().map_err(ProviderError::Unavailable)?;
        let state = random_token().map_err(ProviderError::Unavailable)?;
        let nonce = random_token().map_err(ProviderError::Unavailable)?;

        let url = build_authorize_url(&AuthorizeParams {
            authorize_endpoint: &self.authorize_endpoint,
            client_id: &host.client_id,
            ext_agent_host_id: &host.ext_agent_host_id,
            redirect_uri: &redirect_uri,
            resource: &self.resource,
            state: &state,
            nonce: &nonce,
            code_challenge: &challenge,
            login_hint: &login_hint,
            id_token_hint: &id_token_hint,
            first_registration,
        });
        open_url(&url).map_err(ProviderError::Unavailable)?;

        let query = callback::wait(listener, &state, self.sign_in_timeout, &cancel)?;
        let cb = validate_callback(&query, &state, first_registration, &host.client_id).map_err(ProviderError::Auth)?;

        let client = HttpClient::with_token(&self.http, cancel.clone());
        let response = exchange_code(
            &client,
            &self.token_endpoint,
            &cb.client_id,
            &cb.code,
            &verifier,
            &redirect_uri,
            &self.resource,
        )
        .map_err(|e| e.error)?;

        let now = (self.now)();
        let expected = Expected { issuer: &self.issuer, client_id: &cb.client_id, nonce: &nonce, now };
        let claims = verify_id_token(&client, &self.jwks, &self.jwks_endpoint, &response.id_token, &expected)
            .map_err(ProviderError::Auth)?;
        if !prev_subject.is_empty() && prev_subject != claims.sub {
            return Err(ProviderError::Auth(tr("This is a different ChatGPT account. Sign out first.").into()));
        }

        let mut scopes = split_scopes(&response.scope);
        if scopes.is_empty() {
            scopes = cb.scopes;
        }
        let expires_in = if response.expires_in > 0 { response.expires_in } else { 3600 };
        let record = TokenRecord {
            issuer: self.issuer.clone(),
            subject: claims.sub,
            email: claims.email,
            client_id: cb.client_id.clone(),
            id_token: response.id_token,
            access_token: Secret::new(&response.access_token),
            refresh_token: Secret::new(&response.refresh_token),
            token_type: response.token_type,
            expires_at: now + expires_in,
            scopes,
        };

        let _guard = self.write_guard();
        // Cancelled or signed out while the server was answering: store nothing.
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        if host.client_id != cb.client_id {
            host.client_id = cb.client_id;
            self.host_store.save_host(&host).map_err(store_error)?;
        }
        self.store.save(&record).map_err(store_error)?;
        let mut st = self.lock();
        let enabled = |tokens: &Option<TokenRecord>| tokens.as_ref().is_some_and(|t| t.has_scope(REQUIRED_SCOPE));
        let before = enabled(&st.tokens);
        st.host = host;
        st.tokens = Some(record);
        st.just_enabled |= !before && enabled(&st.tokens);
        st.loaded = true;
        st.needs_reauth = false;
        st.forget_models();
        Ok(())
    }

    pub fn cancel_sign_in(&self) {
        let cancel = self.lock().sign_in_cancel.clone();
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
    }

    /// Forgets the tokens, then asks the server to revoke them. Blocks: call from a worker.
    pub fn sign_out(&self) -> Result<(), ProviderError> {
        self.cancel_sign_in();
        let (record, status) = {
            let _guard = self.write_guard();
            // An unreadable record is still deleted.
            let record = self.loaded().ok().and_then(|st| st.tokens.clone());
            self.store.clear().map_err(store_error)?;
            let mut st = self.lock();
            st.tokens = None;
            st.loaded = true;
            st.needs_reauth = false;
            st.just_enabled = false;
            st.last_error.clear();
            st.forget_models();
            (record, st.status())
        };
        self.emit(status);
        if let Some(rec) = record.filter(|r| !r.refresh_token.is_empty() && !r.client_id.is_empty()) {
            let client = HttpClient::with_token(&self.http, CancelToken::new());
            revoke_token(&client, &self.oidc_config_endpoint, &rec.client_id, rec.refresh_token.expose());
        }
        Ok(())
    }

    pub fn access_token(&self, cancel: &CancelToken) -> Result<String, ProviderError> {
        self.token(false, cancel)
    }

    pub fn force_refresh(&self, cancel: &CancelToken) -> Result<String, ProviderError> {
        self.token(true, cancel)
    }

    fn load_valid(&self) -> Result<TokenRecord, ProviderError> {
        let (record, needs_reauth) = {
            let st = self.loaded()?;
            (st.tokens.clone(), st.needs_reauth)
        };
        let record = record.ok_or_else(|| {
            ProviderError::Auth(if needs_reauth {
                tr("ChatGPT session has expired, sign in again").into()
            } else {
                tr("Not signed in to ChatGPT").into()
            })
        })?;
        if !record.has_scope(REQUIRED_SCOPE) {
            return Err(ProviderError::Auth(tr("ChatGPT plan usage is not enabled for this sign-in").into()));
        }
        Ok(record)
    }

    fn fresh(&self, rec: &TokenRecord) -> bool {
        !rec.access_token.is_empty() && (self.now)() + REFRESH_MARGIN_SECS < rec.expires_at
    }

    fn token(&self, force: bool, cancel: &CancelToken) -> Result<String, ProviderError> {
        let first = self.load_valid()?;
        if !force && self.fresh(&first) {
            return Ok(first.access_token.expose().to_string());
        }
        let _guard = self.write_guard();
        let cur = self.load_valid()?;
        if force && !cur.access_token.is_empty() && cur.access_token != first.access_token {
            return Ok(cur.access_token.expose().to_string());
        }
        if !force && self.fresh(&cur) {
            return Ok(cur.access_token.expose().to_string());
        }
        if cur.refresh_token.is_empty() {
            return Err(ProviderError::Auth(tr("Not signed in to ChatGPT").into()));
        }
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }

        // Not the caller's token: dropping the answer would lose a rotated refresh token.
        let client = HttpClient::with_token(&self.http, CancelToken::new());
        let response = match refresh_token_call(
            &client,
            &self.token_endpoint,
            &cur.client_id,
            cur.refresh_token.expose(),
            &self.resource,
        ) {
            Ok(r) => r,
            Err(e) if e.terminal => {
                // The record is dead whether or not the store lets us delete it.
                let _ = self.store.clear();
                let status = {
                    let mut st = self.lock();
                    st.tokens = None;
                    st.needs_reauth = true;
                    st.last_error = tr("ChatGPT session has expired.").into();
                    st.forget_models();
                    st.status()
                };
                self.emit(status);
                return Err(ProviderError::Auth(tr("ChatGPT session has expired, sign in again").into()));
            }
            Err(e) => return Err(e.error),
        };

        let scopes = split_scopes(&response.scope);
        let expires_in = if response.expires_in > 0 { response.expires_in } else { 3600 };
        let keep = |new: String, old: &str| if new.is_empty() { old.to_string() } else { new };
        let updated = TokenRecord {
            issuer: cur.issuer.clone(),
            subject: cur.subject.clone(),
            email: cur.email.clone(),
            client_id: cur.client_id.clone(),
            id_token: keep(response.id_token, &cur.id_token),
            access_token: Secret::new(&response.access_token),
            refresh_token: Secret::new(keep(response.refresh_token, cur.refresh_token.expose())),
            token_type: keep(response.token_type, &cur.token_type),
            expires_at: (self.now)() + expires_in,
            scopes: if scopes.is_empty() { cur.scopes.clone() } else { scopes },
        };
        self.store.save(&updated).map_err(store_error)?;
        let scope_changed = has_scope(&cur.scopes, REQUIRED_SCOPE) != has_scope(&updated.scopes, REQUIRED_SCOPE);
        let status = {
            let mut st = self.lock();
            st.tokens = Some(updated.clone());
            st.needs_reauth = false;
            st.last_error.clear();
            st.status()
        };
        if scope_changed {
            self.emit(status);
        }
        Ok(updated.access_token.expose().to_string())
    }

    fn models_url(&self) -> String {
        format!("{}/models", self.api_base.trim().trim_end_matches('/'))
    }

    pub fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.list_models_at(&self.models_url())
    }

    /// The cache holds the list of the sign-in's own API base only.
    fn list_models_at(&self, endpoint: &str) -> Result<Vec<ModelInfo>, ProviderError> {
        let cached = endpoint == self.models_url();
        if cached {
            let st = self.lock();
            if !st.models.is_empty() && (self.now)() - st.models_at < MODELS_TTL_SECS {
                return Ok(st.models.clone());
            }
        }
        let cancel = CancelToken::new();
        let token = self.access_token(&cancel)?;
        let http = HttpConfig { total_timeout: Some(Duration::from_secs(10)), ..self.http.clone() };
        let client = HttpClient::with_token(&http, cancel);
        let auth = format!("Bearer {token}");
        let v: Value = client
            .get_json(endpoint, &[("Authorization", auth.as_str()), ("Accept", "application/json")])
            .map_err(|e| ProviderError::from_http(&e))?;
        let models = parse_models(&v);
        if cached {
            let mut st = self.lock();
            st.models = models.clone();
            st.models_at = (self.now)();
        }
        Ok(models)
    }
}

fn store_error(e: String) -> ProviderError {
    ProviderError::Protocol(format!("{}: {e}", tr("Credential store error")))
}
