use super::{invalid, Result};
use crate::http::HttpClient;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const NBU_URL: &str = "https://bank.gov.ua/NBUStatService/v1/statdirectory/exchange?json";
pub const PRIVAT_URL: &str = "https://api.privatbank.ua/p24api/pubinfo?json&exchange&coursid=5";
pub const EXCHANGE_URL: &str = "https://open.er-api.com/v6/latest";
pub const COINGECKO_URL: &str = "https://api.coingecko.com/api/v3";
pub const FIAT_CODES: &[&str] = &[
    "USD", "EUR", "UAH", "GBP", "PLN", "CHF", "JPY", "CAD", "AUD", "CZK", "SEK", "NOK", "DKK", "HUF", "RON", "TRY",
    "CNY", "INR", "BRL", "MXN", "KRW", "SGD", "HKD", "NZD", "ILS", "AED", "SAR", "ZAR", "THB", "MDL", "GEL",
];
pub const CRYPTO_ORDER: &[&str] = &["BTC", "ETH", "SOL", "BNB", "XRP", "DOGE", "TON", "USDT"];
pub fn normalize_provider(p: &str) -> &'static str {
    match p.trim().to_lowercase().as_str() {
        "privat" | "privatbank" => "privat",
        "any" | "any-pair" | "exchangerate" | "open_er" => "any",
        _ => "nbu",
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CashRate {
    pub buy: f64,
    pub sell: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FiatRates {
    pub provider: String,
    pub base: String,
    pub rates: BTreeMap<String, f64>,
    pub names: BTreeMap<String, String>,
    pub cash: BTreeMap<String, CashRate>,
    pub date: String,
    pub source: String,
}
#[derive(Debug, Deserialize)]
pub struct NbuRate {
    pub cc: String,
    #[serde(default)]
    pub txt: String,
    pub rate: f64,
    #[serde(default)]
    pub exchangedate: String,
}
#[derive(Debug, Deserialize)]
pub struct PrivatRate {
    pub ccy: String,
    #[serde(default)]
    pub base_ccy: String,
    pub buy: String,
    pub sale: String,
}
#[derive(Debug, Deserialize)]
pub struct ExchangeRates {
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub base_code: String,
    #[serde(default)]
    pub time_last_update_utc: String,
    pub rates: BTreeMap<String, f64>,
}
fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}
fn fiat(provider: &str, base: &str, source: &str) -> FiatRates {
    FiatRates {
        provider: provider.into(),
        base: base.into(),
        rates: BTreeMap::from([(base.into(), 1.0)]),
        names: BTreeMap::from([(base.into(), base.into())]),
        cash: BTreeMap::new(),
        date: String::new(),
        source: source.into(),
    }
}
pub fn nbu_rates(items: Vec<NbuRate>) -> Result<FiatRates> {
    let mut data = fiat("nbu", "UAH", "NBU");
    for item in items {
        let code = item.cc.trim().to_uppercase();
        if !code.is_empty() && positive(item.rate) {
            data.rates.insert(code.clone(), item.rate);
            data.names.insert(code, item.txt);
        }
        if !item.exchangedate.is_empty() {
            data.date = item.exchangedate;
        }
    }
    if data.rates.len() < 2 {
        return Err(invalid("NBU returned no rates"));
    }
    Ok(data)
}
pub fn privat_rates(items: Vec<PrivatRate>) -> Result<FiatRates> {
    let mut data = fiat("privat", "UAH", "PrivatBank");
    for item in items {
        let code = item.ccy.trim().to_uppercase();
        let base = item.base_ccy.trim().to_uppercase();
        if code.is_empty() || (!base.is_empty() && base != "UAH") {
            continue;
        }
        if let (Ok(buy), Ok(sell)) = (item.buy.parse::<f64>(), item.sale.parse::<f64>()) {
            if positive(buy) && positive(sell) {
                data.rates.insert(code.clone(), buy / 2.0 + sell / 2.0);
                data.names.insert(code.clone(), code.clone());
                data.cash.insert(code, CashRate { buy, sell });
            }
        }
    }
    if data.rates.len() < 2 {
        return Err(invalid("PrivatBank returned no rates"));
    }
    Ok(data)
}
pub fn exchange_rates(er: ExchangeRates, requested_base: &str) -> Result<FiatRates> {
    if (!er.result.is_empty() && er.result != "success") || er.rates.is_empty() {
        return Err(invalid("ExchangeRate API returned no rates"));
    }
    let base =
        if er.base_code.trim().is_empty() { requested_base.to_uppercase() } else { er.base_code.trim().to_uppercase() };
    let mut data = fiat("any", &base, "ExchangeRate API");
    for (code, rate) in er.rates {
        let code = code.trim().to_uppercase();
        if !code.is_empty() && positive(rate) && positive(1.0 / rate) {
            data.rates.insert(code.clone(), 1.0 / rate);
            data.names.insert(code.clone(), code);
        }
    }
    data.rates.insert(base, 1.0);
    data.date = super::news::provider_date(&er.time_last_update_utc).unwrap_or_default();
    Ok(data)
}
pub fn parse_nbu(bytes: &[u8]) -> Result<FiatRates> {
    nbu_rates(super::parse(bytes)?)
}
pub fn parse_privat(bytes: &[u8]) -> Result<FiatRates> {
    privat_rates(super::parse(bytes)?)
}
pub fn parse_exchange(bytes: &[u8], base: &str) -> Result<FiatRates> {
    exchange_rates(super::parse(bytes)?, base)
}
pub fn fetch_nbu(client: &HttpClient, endpoint: &str, privat: Option<&str>) -> Result<FiatRates> {
    let mut data = nbu_rates(client.get_json(endpoint, &[])?)?;
    if let Some(cash) = privat.and_then(|url| fetch_privat(client, url).ok()) {
        data.cash = cash.cash;
        if !data.cash.is_empty() {
            data.source = "NBU / PrivatBank".into();
        }
    }
    Ok(data)
}
pub fn fetch_privat(client: &HttpClient, endpoint: &str) -> Result<FiatRates> {
    privat_rates(client.get_json(endpoint, &[])?)
}
fn exchange_url(endpoint: &str, base: &str) -> String {
    let base = super::encode(base);
    if endpoint.contains("%s") {
        endpoint.replace("%s", &base)
    } else {
        format!("{}/{base}", endpoint.trim_end_matches('/'))
    }
}
pub fn fetch_exchange(client: &HttpClient, endpoint: &str, base: &str) -> Result<FiatRates> {
    exchange_rates(client.get_json(&exchange_url(endpoint, base), &[])?, base)
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CurrencyOption {
    pub code: String,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CurrencyRateItem {
    pub code: String,
    pub name: String,
    pub rate: f64,
    pub cash_rate: Option<CashRate>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Conversion {
    pub from: String,
    pub to: String,
    pub amount: f64,
    pub result: f64,
    pub rate: f64,
    pub source: String,
    pub date: String,
    pub main_rates: Vec<CurrencyRateItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub provider: String,
    pub base: String,
    pub quote: String,
    pub crypto_coin: String,
    pub crypto_quote: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            provider: "nbu".into(),
            base: "USD".into(),
            quote: "UAH".into(),
            crypto_coin: "BTC".into(),
            crypto_quote: "USD".into(),
        }
    }
}
impl Config {
    pub fn new(provider: &str, base: &str, quote: &str, coin: &str, crypto_quote: &str) -> Self {
        let fallback = |v: &str, d: &str| if v.trim().is_empty() { d.into() } else { super::input::normalize_code(v) };
        Self {
            provider: normalize_provider(provider).into(),
            base: fallback(base, "USD"),
            quote: fallback(quote, "UAH"),
            crypto_coin: fallback(coin, "BTC"),
            crypto_quote: fallback(crypto_quote, "USD"),
        }
    }
    pub fn pair(&self, from: &str, to: &str, crypto: bool) -> (String, String) {
        let (base, quote) = if crypto { (&self.crypto_coin, &self.crypto_quote) } else { (&self.base, &self.quote) };
        let from = if from.trim().is_empty() { base.clone() } else { super::input::normalize_code(from) };
        let to = if !to.trim().is_empty() {
            super::input::normalize_code(to)
        } else if &from != quote {
            quote.clone()
        } else if base != &from {
            base.clone()
        } else if from != "USD" {
            "USD".into()
        } else {
            "EUR".into()
        };
        (from, to)
    }
}
pub fn convert(data: &FiatRates, amount: f64, from: &str, to: &str) -> Result<Conversion> {
    if !amount.is_finite() {
        return Err(invalid("invalid amount"));
    }
    let price =
        |c: &str| data.rates.get(c).copied().filter(|v| positive(*v)).ok_or_else(|| invalid("unknown currency"));
    let denominator = price(to)?;
    let rate = price(from)? / denominator;
    let mut seen = BTreeSet::from([to]);
    let mut main_rates = Vec::new();
    for code in [from, "USD", "EUR", "PLN", "GBP", "CHF", "UAH"] {
        if !seen.insert(code) {
            continue;
        }
        if let Ok(value) = price(code) {
            main_rates.push(CurrencyRateItem {
                code: code.into(),
                name: data.names.get(code).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| code.into()),
                rate: value / denominator,
                cash_rate: if to == "UAH" { data.cash.get(code).cloned() } else { None },
            });
        }
        if main_rates.len() == 5 {
            break;
        }
    }
    if !rate.is_finite() || !(amount * rate).is_finite() {
        return Err(invalid("conversion overflow"));
    }
    Ok(Conversion {
        from: from.into(),
        to: to.into(),
        amount,
        result: amount * rate,
        rate,
        source: data.source.clone(),
        date: data.date.clone(),
        main_rates,
    })
}
pub fn fiat_options(names: BTreeMap<String, String>) -> Vec<CurrencyOption> {
    let mut items: Vec<_> = names
        .into_iter()
        .map(|(code, name)| CurrencyOption { name: if name.is_empty() { code.clone() } else { name }, code })
        .collect();
    items.sort_by_key(|i| (FIAT_CODES[..10].iter().position(|c| *c == i.code).unwrap_or(10), i.code.clone()));
    items
}
pub fn default_fiat_options() -> Vec<CurrencyOption> {
    fiat_options(FIAT_CODES.iter().map(|c| (c.to_string(), c.to_string())).collect())
}
pub fn fetch_fiat_list(client: &HttpClient, nbu: &str, exchange: &str) -> Result<Vec<CurrencyOption>> {
    let mut names = BTreeMap::new();
    if let Ok(items) = client.get_json::<Vec<NbuRate>>(nbu, &[]) {
        if !items.is_empty() {
            names.insert("UAH".into(), "Українська гривня".into());
        }
        for item in items {
            let c = item.cc.trim().to_uppercase();
            if !c.is_empty() {
                names.insert(c, item.txt.trim().into());
            }
        }
    }
    if let Ok(data) = fetch_exchange(client, exchange, "USD") {
        for code in data.rates.keys() {
            names.entry(code.clone()).or_insert_with(|| code.clone());
        }
    }
    if names.is_empty() {
        return Err(invalid("fiat list unavailable"));
    }
    Ok(fiat_options(names))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CryptoOption {
    pub id: String,
    pub symbol: String,
    pub name: String,
}
pub fn crypto_options(items: Vec<CryptoOption>) -> Vec<CryptoOption> {
    let mut seen = BTreeSet::new();
    items
        .into_iter()
        .filter_map(|mut i| {
            i.id = i.id.trim().into();
            i.symbol = i.symbol.trim().to_uppercase();
            i.name = i.name.trim().into();
            if i.id.is_empty() || i.symbol.is_empty() || !seen.insert(i.symbol.clone()) {
                return None;
            }
            if i.name.is_empty() {
                i.name = i.symbol.clone();
            }
            Some(i)
        })
        .collect()
}
pub fn fetch_crypto_list(client: &HttpClient, endpoint: &str) -> Result<Vec<CryptoOption>> {
    let url = format!(
        "{}/coins/markets?vs_currency=usd&order=market_cap_desc&per_page=250&page=1&sparkline=false",
        endpoint.trim_end_matches('/')
    );
    let items = crypto_options(client.get_json(&url, &[])?);
    if items.is_empty() {
        return Err(invalid("crypto list unavailable"));
    }
    Ok(items)
}
pub fn resolve_coin(client: &HttpClient, endpoint: &str, symbol: &str, list: &[CryptoOption]) -> Result<CryptoOption> {
    let normalized = super::input::normalize_code(symbol);
    if let Some(c) = default_crypto_options()
        .into_iter()
        .chain(list.iter().cloned())
        .find(|c| c.symbol == normalized || c.id.eq_ignore_ascii_case(symbol))
    {
        return Ok(c);
    }
    if let Ok(Some(c)) = search_coin(client, endpoint, symbol) {
        return Ok(c);
    }
    Ok(CryptoOption { id: symbol.trim().to_lowercase(), symbol: normalized.clone(), name: normalized })
}
/// The service's own answer: `Ok(None)` when it knows no such coin.
pub fn search_coin(client: &HttpClient, endpoint: &str, symbol: &str) -> Result<Option<CryptoOption>> {
    #[derive(Deserialize)]
    struct Search {
        coins: Vec<CryptoOption>,
    }
    let normalized = super::input::normalize_code(symbol);
    let url = format!("{}/search?query={}", endpoint.trim_end_matches('/'), super::encode(&normalized));
    let result: Search = client.get_json(&url, &[])?;
    Ok(crypto_options(result.coins).into_iter().find(|c| c.symbol == normalized || c.id.eq_ignore_ascii_case(symbol)))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CryptoRates {
    pub prices: BTreeMap<String, BTreeMap<String, f64>>,
    pub changes: BTreeMap<String, BTreeMap<String, f64>>,
}
pub fn crypto_rates(wire: BTreeMap<String, BTreeMap<String, f64>>, coins: &[CryptoOption]) -> Result<CryptoRates> {
    let mut data = CryptoRates { prices: BTreeMap::new(), changes: BTreeMap::new() };
    for coin in coins {
        if let Some(values) = wire.get(&coin.id) {
            let mut prices = BTreeMap::new();
            let mut changes = BTreeMap::new();
            for (quote, value) in values {
                if let Some(q) = quote.strip_suffix("_24h_change") {
                    if value.is_finite() {
                        changes.insert(q.into(), *value);
                    }
                } else if positive(*value) {
                    prices.insert(quote.to_lowercase(), *value);
                }
            }
            if !prices.is_empty() {
                data.prices.insert(coin.symbol.clone(), prices);
                data.changes.insert(coin.symbol.clone(), changes);
            }
        }
    }
    if data.prices.is_empty() {
        return Err(invalid("crypto rates unavailable"));
    }
    Ok(data)
}
pub fn parse_crypto(bytes: &[u8], coins: &[CryptoOption]) -> Result<CryptoRates> {
    crypto_rates(super::parse(bytes)?, coins)
}
pub fn fetch_crypto(
    client: &HttpClient,
    endpoint: &str,
    coins: &[CryptoOption],
    quotes: &[String],
) -> Result<CryptoRates> {
    let mut wanted = vec!["usd".to_owned(), "uah".to_owned()];
    wanted.extend_from_slice(quotes);
    fetch_crypto_quotes(client, endpoint, coins, &wanted)
}

/// Exact quote set for readers that already specify their complete request.
pub fn fetch_crypto_quotes(
    client: &HttpClient,
    endpoint: &str,
    coins: &[CryptoOption],
    quotes: &[String],
) -> Result<CryptoRates> {
    let ids: BTreeSet<_> = coins.iter().map(|c| c.id.as_str()).collect();
    let quote_set: BTreeSet<_> = quotes.iter().map(|s| s.trim().to_lowercase()).collect();
    let url = format!(
        "{}/simple/price?ids={}&vs_currencies={}&include_24hr_change=true",
        endpoint.trim_end_matches('/'),
        super::encode(&ids.into_iter().collect::<Vec<_>>().join(",")),
        super::encode(&quote_set.into_iter().collect::<Vec<_>>().join(","))
    );
    crypto_rates(client.get_json(&url, &[])?, coins)
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CryptoConversion {
    pub from: String,
    pub to: String,
    pub amount: f64,
    pub rate: f64,
    pub result: f64,
    pub change_24h_percent: f64,
    pub source: String,
}
pub fn convert_crypto(
    data: &CryptoRates,
    amount: f64,
    from: &str,
    to: &str,
    fiat_codes: &[String],
) -> Result<CryptoConversion> {
    if !amount.is_finite() {
        return Err(invalid("invalid amount"));
    }
    let is_fiat = |c: &str| FIAT_CODES.contains(&c) || fiat_codes.iter().any(|s| s == c);
    let price = |coin: &str, q: &str| {
        data.prices.get(coin).and_then(|m| m.get(&q.to_lowercase())).copied().filter(|v| positive(*v))
    };
    let (rate, coin, q) = if from == to {
        (Some(1.0), from, to)
    } else {
        match (is_fiat(from), is_fiat(to)) {
            (false, true) => (price(from, to), from, to),
            (true, false) => (price(to, from).map(|p| 1.0 / p), to, from),
            (false, false) => (price(from, "usd").zip(price(to, "usd")).map(|(a, b)| a / b), from, "usd"),
            (true, true) => (price("BTC", to).zip(price("BTC", from)).map(|(a, b)| a / b), "BTC", to),
        }
    };
    let rate = rate.filter(|r| positive(*r)).ok_or_else(|| invalid("unknown currency or cryptocurrency"))?;
    let amount = if amount <= 0.0 { 1.0 } else { amount };
    if !(amount * rate).is_finite() {
        return Err(invalid("conversion overflow"));
    }
    let change = data
        .changes
        .get(coin)
        .map(|m| m.get(&q.to_lowercase()).filter(|v| **v != 0.0).or_else(|| m.get("usd")).copied().unwrap_or(0.0))
        .unwrap_or(0.0);
    Ok(CryptoConversion {
        from: from.into(),
        to: to.into(),
        amount,
        rate,
        result: amount * rate,
        change_24h_percent: change,
        source: "CoinGecko".into(),
    })
}

pub fn default_crypto_options() -> Vec<CryptoOption> {
    let mut items = vec![
        CryptoOption { id: "bitcoin".into(), symbol: "BTC".into(), name: "Bitcoin".into() },
        CryptoOption { id: "ethereum".into(), symbol: "ETH".into(), name: "Ethereum".into() },
        CryptoOption { id: "solana".into(), symbol: "SOL".into(), name: "Solana".into() },
        CryptoOption { id: "binancecoin".into(), symbol: "BNB".into(), name: "BNB".into() },
        CryptoOption { id: "ripple".into(), symbol: "XRP".into(), name: "Ripple".into() },
        CryptoOption { id: "dogecoin".into(), symbol: "DOGE".into(), name: "Dogecoin".into() },
        CryptoOption { id: "the-open-network".into(), symbol: "TON".into(), name: "Toncoin".into() },
        CryptoOption { id: "tether".into(), symbol: "USDT".into(), name: "Tether".into() },
        CryptoOption { id: "usd-coin".into(), symbol: "USDC".into(), name: "USD Coin".into() },
        CryptoOption { id: "cardano".into(), symbol: "ADA".into(), name: "Cardano".into() },
        CryptoOption { id: "litecoin".into(), symbol: "LTC".into(), name: "Litecoin".into() },
        CryptoOption { id: "avalanche-2".into(), symbol: "AVAX".into(), name: "Avalanche".into() },
        CryptoOption { id: "polkadot".into(), symbol: "DOT".into(), name: "Polkadot".into() },
        CryptoOption { id: "chainlink".into(), symbol: "LINK".into(), name: "Chainlink".into() },
        CryptoOption { id: "tron".into(), symbol: "TRX".into(), name: "TRON".into() },
        CryptoOption { id: "sui".into(), symbol: "SUI".into(), name: "Sui".into() },
        CryptoOption { id: "shiba-inu".into(), symbol: "SHIB".into(), name: "Shiba Inu".into() },
        CryptoOption { id: "pepe".into(), symbol: "PEPE".into(), name: "Pepe".into() },
        CryptoOption { id: "arbitrum".into(), symbol: "ARB".into(), name: "Arbitrum".into() },
        CryptoOption { id: "optimism".into(), symbol: "OP".into(), name: "Optimism".into() },
        CryptoOption { id: "cosmos".into(), symbol: "ATOM".into(), name: "Cosmos".into() },
        CryptoOption { id: "near".into(), symbol: "NEAR".into(), name: "NEAR Protocol".into() },
        CryptoOption { id: "aptos".into(), symbol: "APT".into(), name: "Aptos".into() },
        CryptoOption { id: "uniswap".into(), symbol: "UNI".into(), name: "Uniswap".into() },
        CryptoOption { id: "stellar".into(), symbol: "XLM".into(), name: "Stellar".into() },
        CryptoOption { id: "bitcoin-cash".into(), symbol: "BCH".into(), name: "Bitcoin Cash".into() },
        CryptoOption { id: "monero".into(), symbol: "XMR".into(), name: "Monero".into() },
        CryptoOption { id: "aave".into(), symbol: "AAVE".into(), name: "Aave".into() },
        CryptoOption { id: "algorand".into(), symbol: "ALGO".into(), name: "Algorand".into() },
        CryptoOption { id: "filecoin".into(), symbol: "FIL".into(), name: "Filecoin".into() },
        CryptoOption { id: "polygon-ecosystem-token".into(), symbol: "MATIC".into(), name: "Polygon".into() },
        CryptoOption { id: "polygon-ecosystem-token".into(), symbol: "POL".into(), name: "Polygon".into() },
    ];
    items.sort_by_key(|c| (CRYPTO_ORDER.iter().position(|s| *s == c.symbol).unwrap_or(8), c.symbol.clone()));
    items
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CryptoRateItem {
    pub symbol: String,
    pub name: String,
    pub price_usd: f64,
    pub price_uah: f64,
    pub price_quote: f64,
    pub quote_currency: String,
    pub change_24h_percent: f64,
    pub high_24h: f64,
    pub low_24h: f64,
}
/// Display the requested coin first, then the Go widget's usual market list.
pub fn main_cryptos(data: &CryptoRates, from: &str, quote: &str, list: &[CryptoOption]) -> Vec<CryptoRateItem> {
    let order: Vec<String> = CRYPTO_ORDER.iter().map(|s| (*s).to_string()).collect();
    main_cryptos_for(data, from, quote, list, &order)
}

/// Display the requested coin first, followed by the configured coin order.
pub fn main_cryptos_for(
    data: &CryptoRates,
    from: &str,
    quote: &str,
    list: &[CryptoOption],
    order: &[String],
) -> Vec<CryptoRateItem> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for symbol in std::iter::once(from).chain(order.iter().map(String::as_str)) {
        if !seen.insert(symbol) {
            continue;
        }
        let Some(prices) = data.prices.get(symbol) else {
            continue;
        };
        let q = quote.to_lowercase();
        let price = |q: &str| prices.get(q).copied().unwrap_or(0.0);
        let change = data
            .changes
            .get(symbol)
            .and_then(|m| m.get(&q).filter(|n| **n != 0.0).or_else(|| m.get("usd")))
            .copied()
            .unwrap_or(0.0);
        let name = list.iter().find(|c| c.symbol == symbol).map(|c| c.name.clone()).unwrap_or_else(|| symbol.into());
        result.push(CryptoRateItem {
            symbol: symbol.into(),
            name,
            price_usd: price("usd"),
            price_uah: price("uah"),
            price_quote: price(&q),
            quote_currency: quote.to_uppercase(),
            change_24h_percent: change,
            high_24h: 0.0,
            low_24h: 0.0,
        });
    }
    result
}

impl FiatRates {
    pub fn covers(&self, from: &str, to: &str) -> bool {
        [from, to].iter().all(|c| self.rates.get(*c).is_some_and(|v| positive(*v)))
    }
}
impl CryptoRates {
    pub fn covers(&self, coins: &[String], quotes: &[String]) -> bool {
        coins.iter().all(|coin| {
            self.prices.get(coin).is_some_and(|prices| {
                quotes.iter().all(|q| prices.get(&q.to_lowercase()).is_some_and(|v| positive(*v)))
            })
        })
    }
    /// Retain previously fetched quotes when a later response covers another pair.
    pub fn merge(&mut self, newer: Self) {
        for (coin, prices) in newer.prices {
            self.prices.entry(coin).or_default().extend(prices);
        }
        for (coin, changes) in newer.changes {
            self.changes.entry(coin).or_default().extend(changes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_cryptos_for_uses_configured_order() {
        let mut prices = BTreeMap::new();
        prices.insert("BTC".into(), BTreeMap::from([("usd".into(), 90_000.0)]));
        prices.insert("TON".into(), BTreeMap::from([("usd".into(), 5.5)]));
        prices.insert("ETH".into(), BTreeMap::from([("usd".into(), 3_000.0)]));
        let data = CryptoRates { prices, changes: BTreeMap::new() };
        let list = default_crypto_options();
        let order = vec!["TON".into(), "ETH".into()];
        let items = main_cryptos_for(&data, "TON", "USD", &list, &order);
        let symbols: Vec<&str> = items.iter().map(|i| i.symbol.as_str()).collect();
        assert_eq!(symbols, ["TON", "ETH"]);
    }
}
