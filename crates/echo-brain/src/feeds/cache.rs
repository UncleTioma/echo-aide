//! JSON persistence without filesystem ownership, clocks, timers, or threads.
use super::{invalid, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub enum Feed {
    Weather,
    Coordinates,
    Nbu,
    Privat,
    ExchangeRate,
    Crypto,
    FiatList,
    CryptoList,
    News,
}
impl Feed {
    pub fn ttl(self) -> u64 {
        match self {
            Self::Weather => 900,
            Self::Coordinates => 86400 * 30,
            Self::Nbu | Self::ExchangeRate => 3600,
            Self::Privat => 1800,
            Self::Crypto => 300,
            Self::FiatList | Self::CryptoList => 86400,
            Self::News => 900,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry<T> {
    pub timestamp: u64,
    pub value: T,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Cached<T> {
    pub value: T,
    pub stale: bool,
}
impl<T> Entry<T> {
    pub fn stale(&self, now: u64, feed: Feed) -> bool {
        now < self.timestamp || now.saturating_sub(self.timestamp) >= feed.ttl()
    }
}
pub trait CacheStore {
    fn read(&self, key: &str) -> std::io::Result<Option<Vec<u8>>>;
    /// Implementations should atomically replace the previous file.
    fn write(&mut self, key: &str, bytes: &[u8]) -> std::io::Result<()>;
}
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<Entry<T>> {
    super::parse(bytes)
}
pub fn encode<T: Serialize>(entry: &Entry<T>) -> Result<Vec<u8>> {
    serde_json::to_vec(entry).map_err(|e| invalid(&e.to_string()))
}
pub fn load<T: DeserializeOwned>(store: &impl CacheStore, key: &str) -> Result<Option<Entry<T>>> {
    store.read(key).map_err(|e| invalid(&e.to_string()))?.map(|b| decode(&b)).transpose()
}
pub fn save<T: Serialize>(store: &mut impl CacheStore, key: &str, entry: &Entry<T>) -> Result<()> {
    store.write(key, &encode(entry)?).map_err(|e| invalid(&e.to_string()))
}
pub type Refresh<T> = (Entry<T>, Cached<T>);

/// Failed refreshes never replace the last valid value or advance its timestamp.
pub fn refresh<T: Clone>(
    old: Option<&Entry<T>>,
    now: u64,
    feed: Feed,
    force: bool,
    fetch: impl FnOnce() -> Result<T>,
) -> Result<Refresh<T>> {
    if let Some(e) = old.filter(|e| !force && !e.stale(now, feed)) {
        return Ok((e.clone(), Cached { value: e.value.clone(), stale: false }));
    }
    match fetch() {
        Ok(value) => Ok((Entry { timestamp: now, value: value.clone() }, Cached { value, stale: false })),
        Err(error) => match old {
            Some(e) => Ok((e.clone(), Cached { value: e.value.clone(), stale: true })),
            None => Err(error),
        },
    }
}

/// Lists have useful built-in choices on first-run network failure. Defaults
/// remain stale and are not written as a successful provider response.
pub fn refresh_list<T: Clone>(
    old: Option<&Entry<Vec<T>>>,
    now: u64,
    feed: Feed,
    defaults: impl FnOnce() -> Vec<T>,
    fetch: impl FnOnce() -> Result<Vec<T>>,
) -> Result<Refresh<Vec<T>>> {
    match refresh(old, now, feed, false, || {
        let values = fetch()?;
        if values.is_empty() {
            Err(invalid("empty provider list"))
        } else {
            Ok(values)
        }
    }) {
        Ok(result) => Ok(result),
        Err(_) => {
            let value = defaults();
            Ok((Entry { timestamp: 0, value: value.clone() }, Cached { value, stale: true }))
        }
    }
}
