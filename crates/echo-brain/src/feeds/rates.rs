//! Currency and crypto rates through the shared cache: the bar, popups, chat and Spotlight
//! ask here, so one answer serves them all and crypto coins go out in one request.

use std::collections::BTreeSet;

use super::{
    cache::Feed,
    currency::{self, CryptoOption, CryptoRates, FiatRates},
    shared::{Failure, Got, Policy, SharedFeeds},
};
use crate::http::{CancelToken, HttpClient};

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub coingecko: String,
    pub nbu: String,
    pub privat: String,
    pub exchange: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            coingecko: currency::COINGECKO_URL.into(),
            nbu: currency::NBU_URL.into(),
            privat: currency::PRIVAT_URL.into(),
            exchange: currency::EXCHANGE_URL.into(),
        }
    }
}

const DAY: u64 = 86_400;
/// A crypto price older than a day says nothing; a day's bank rate still does for a week.
const CRYPTO_KEEP: u64 = DAY;
const FIAT_KEEP: u64 = 7 * DAY;

/// The id of a coin outside the built-in list, searched once and remembered. A search that
/// could not be made falls back to the symbol, which is not remembered.
fn coin(
    feeds: &SharedFeeds,
    client: &HttpClient,
    ends: &Endpoints,
    symbol: &str,
    cancel: &CancelToken,
) -> CryptoOption {
    let guess = CryptoOption { id: symbol.to_lowercase(), symbol: symbol.into(), name: symbol.into() };
    let policy = Policy { ttl: 30 * DAY, keep: 365 * DAY };
    feeds
        .get(&format!("coin-{symbol}"), policy, &[], false, cancel, |_| {
            currency::search_coin(client, &ends.coingecko, symbol)
        })
        .ok()
        .and_then(|got| got.value)
        .unwrap_or(guess)
}

/// Prices of the built-in coins and `symbols` in USD, UAH and `quotes`, plus the coin list
/// naming them. One `/simple/price` request whatever the number of coins and askers.
#[allow(clippy::too_many_arguments)]
pub fn crypto(
    feeds: &SharedFeeds,
    client: &HttpClient,
    ends: &Endpoints,
    symbols: &[String],
    quotes: &[String],
    force: bool,
    cancel: &CancelToken,
) -> Result<(Vec<CryptoOption>, Got<CryptoRates>), Failure> {
    crypto_selected(feeds, client, ends, symbols, quotes, force, cancel, false)
}

/// The ticket asks only for selected coins and quote currencies.
#[allow(clippy::too_many_arguments)]
pub fn crypto_selected(
    feeds: &SharedFeeds,
    client: &HttpClient,
    ends: &Endpoints,
    symbols: &[String],
    quotes: &[String],
    force: bool,
    cancel: &CancelToken,
    selected_only: bool,
) -> Result<(Vec<CryptoOption>, Got<CryptoRates>), Failure> {
    let mut coins = currency::default_crypto_options();
    if selected_only {
        coins.retain(|c| symbols.contains(&c.symbol));
    }
    for symbol in symbols {
        let symbol = super::input::normalize_code(symbol);
        if symbol.is_empty() || currency::FIAT_CODES.contains(&symbol.as_str()) {
            continue;
        }
        if !coins.iter().any(|c| c.symbol == symbol) {
            coins.push(coin(feeds, client, ends, &symbol, cancel));
        }
    }
    let mut want: Vec<String> = coins.iter().map(|c| format!("c:{}={}", c.symbol, c.id)).collect();
    let defaults = if selected_only { Vec::new() } else { vec!["usd".to_owned(), "uah".to_owned()] };
    want.extend(defaults.iter().chain(quotes).map(|q| format!("q:{}", q.to_lowercase())));
    let policy = Policy { ttl: Feed::Crypto.ttl(), keep: CRYPTO_KEEP };
    let got = feeds.get(CRYPTO_KEY, policy, &want, force, cancel, |tags: &BTreeSet<String>| {
        let asked: Vec<CryptoOption> = tags
            .iter()
            .filter_map(|t| t.strip_prefix("c:")?.split_once('='))
            .map(|(symbol, id)| CryptoOption { id: id.into(), symbol: symbol.into(), name: symbol.into() })
            .collect();
        let quotes: Vec<String> = tags.iter().filter_map(|t| t.strip_prefix("q:")).map(str::to_owned).collect();
        currency::fetch_crypto_quotes(client, &ends.coingecko, &asked, &quotes)
    })?;
    Ok((coins, got))
}

/// The shared cache's key of the crypto prices.
pub const CRYPTO_KEY: &str = "crypto";

/// The shared cache's key of `provider`'s rates.
pub fn fiat_key(provider: &str, base: &str) -> String {
    match provider {
        "privat" => "privat".into(),
        "any" => format!("exchange-{base}"),
        _ => "nbu".into(),
    }
}

/// Bank rates of `provider` (`base` matters only for the any-pair service).
pub fn fiat(
    feeds: &SharedFeeds,
    client: &HttpClient,
    ends: &Endpoints,
    provider: &str,
    base: &str,
    cancel: &CancelToken,
) -> Result<Got<FiatRates>, Failure> {
    let feed = match provider {
        "privat" => Feed::Privat,
        "any" => Feed::ExchangeRate,
        _ => Feed::Nbu,
    };
    let policy = Policy { ttl: feed.ttl(), keep: FIAT_KEEP };
    feeds.get(&fiat_key(provider, base), policy, &[], false, cancel, |_| match provider {
        "privat" => currency::fetch_privat(client, &ends.privat),
        "any" => currency::fetch_exchange(client, &ends.exchange, base),
        _ => currency::fetch_nbu(client, &ends.nbu, Some(&ends.privat)),
    })
}
