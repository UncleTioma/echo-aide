//! Where the sign-in lives: tokens only in the Windows credential store.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::oauth::{has_scope, DYNAMIC_CLIENT_ID};
use crate::providers::call::Secret;

// Not "chatgpt": imported legacy settings may write that name as a plain key.
const TOKEN_CRED_KEY: &str = "chatgpt_oauth";
const HOST_CRED_KEY: &str = "chatgpt_host";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostRecord {
    #[serde(default)]
    pub ext_agent_host_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
}

impl HostRecord {
    pub(super) fn sanitized(mut self) -> Self {
        if self.client_id == DYNAMIC_CLIENT_ID {
            self.client_id.clear();
        }
        self
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct TokenRecord {
    pub issuer: String,
    pub subject: String,
    pub email: String,
    pub client_id: String,
    pub id_token: String,
    pub access_token: Secret,
    pub refresh_token: Secret,
    pub token_type: String,
    pub expires_at: i64,
    pub scopes: Vec<String>,
}

impl std::fmt::Debug for TokenRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenRecord")
            .field("email", &self.email)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl TokenRecord {
    pub(super) fn has_scope(&self, s: &str) -> bool {
        has_scope(&self.scopes, s)
    }
}

pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<TokenRecord>, String>;
    fn save(&self, record: &TokenRecord) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

pub trait HostStore: Send + Sync {
    fn load_host(&self) -> Result<Option<HostRecord>, String>;
    fn save_host(&self, host: &HostRecord) -> Result<(), String>;
}

#[derive(Default)]
pub struct MemoryTokenStore(Mutex<Option<TokenRecord>>);

impl MemoryTokenStore {
    pub fn with(record: TokenRecord) -> Self {
        Self(Mutex::new(Some(record)))
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Result<Option<TokenRecord>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.clone())
    }
    fn save(&self, r: &TokenRecord) -> Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = Some(r.clone());
        Ok(())
    }
    fn clear(&self) -> Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = None;
        Ok(())
    }
}

#[derive(Default)]
pub struct MemoryHostStore(Mutex<Option<HostRecord>>);

impl HostStore for MemoryHostStore {
    fn load_host(&self) -> Result<Option<HostRecord>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.clone().map(HostRecord::sanitized))
    }
    fn save_host(&self, host: &HostRecord) -> Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = Some(host.clone().sanitized());
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct StoredTokenRecord {
    #[serde(default)]
    issuer: String,
    #[serde(default)]
    subject: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    email: String,
    #[serde(default)]
    client_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    id_token: String,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    token_type: String,
    #[serde(default)]
    expires_at: i64,
    #[serde(default)]
    scopes: Vec<String>,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CredentialTokenStore;

#[cfg(windows)]
impl TokenStore for CredentialTokenStore {
    fn load(&self) -> Result<Option<TokenRecord>, String> {
        let Some(raw) = echo_platform::credentials::read_chunked(TOKEN_CRED_KEY).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let Ok(dto) = serde_json::from_str::<StoredTokenRecord>(raw.expose()) else {
            return Ok(None);
        };
        Ok(Some(TokenRecord {
            issuer: dto.issuer,
            subject: dto.subject,
            email: dto.email,
            client_id: dto.client_id,
            id_token: dto.id_token,
            access_token: Secret::new(dto.access_token),
            refresh_token: Secret::new(dto.refresh_token),
            token_type: dto.token_type,
            expires_at: dto.expires_at,
            scopes: dto.scopes,
        }))
    }

    fn save(&self, r: &TokenRecord) -> Result<(), String> {
        let dto = StoredTokenRecord {
            issuer: r.issuer.clone(),
            subject: r.subject.clone(),
            email: r.email.clone(),
            client_id: r.client_id.clone(),
            id_token: r.id_token.clone(),
            access_token: r.access_token.expose().to_string(),
            refresh_token: r.refresh_token.expose().to_string(),
            token_type: r.token_type.clone(),
            expires_at: r.expires_at,
            scopes: r.scopes.clone(),
        };
        let json = serde_json::to_string(&dto).map_err(|e| e.to_string())?;
        let secret = echo_platform::credentials::SecretString::new(json);
        echo_platform::credentials::write_chunked(TOKEN_CRED_KEY, secret.expose()).map_err(|e| e.to_string())
    }

    fn clear(&self) -> Result<(), String> {
        echo_platform::credentials::delete_chunked(TOKEN_CRED_KEY).map(|_| ()).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CredentialHostStore;

#[cfg(windows)]
impl HostStore for CredentialHostStore {
    fn load_host(&self) -> Result<Option<HostRecord>, String> {
        let Some(raw) = echo_platform::credentials::read(HOST_CRED_KEY).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let host: HostRecord = serde_json::from_str(raw.expose()).map_err(|_| "unreadable host record".to_string())?;
        Ok(Some(host.sanitized()))
    }

    fn save_host(&self, host: &HostRecord) -> Result<(), String> {
        let json = serde_json::to_string(&host.clone().sanitized()).map_err(|e| e.to_string())?;
        echo_platform::credentials::write(HOST_CRED_KEY, &json).map_err(|e| e.to_string())
    }
}
