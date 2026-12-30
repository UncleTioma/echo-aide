use crate::i18n::tr;
use crate::settings::Settings;

use super::{Context, Id};

pub const PROVIDERS: [(&str, &str); 8] = [
    ("gemini", "Gemini"),
    ("chatgpt", "ChatGPT"),
    ("claude", "Claude"),
    ("claude_code", "Claude Code"),
    ("openai", "OpenAI & compatible"),
    ("ollama", "Ollama"),
    ("lmstudio", "LM Studio"),
    ("local", "Built-in model"),
];

pub const SHELL_MODES: [(&str, &str, &str); 3] = [
    ("assistant", "Assistant only", "Standard Windows taskbar"),
    ("assistant_bar", "Assistant + Bar", "Echo Bar with the Echo pill"),
    ("bar", "Bar only", "Assistant opens from the Echo pill"),
];

pub struct VoiceMeta {
    pub id: &'static str,
    pub lang: &'static str,
    pub name: &'static str,
    pub quality: &'static str,
    pub size: &'static str,
}

/// The voices on offer, all under free licences.
pub const TTS_VOICES: [VoiceMeta; 6] = [
    VoiceMeta { id: "en_US-kristin-medium", lang: "EN", name: "Kristin", quality: "Medium (22kHz)", size: "61 MB" },
    VoiceMeta { id: "uk_UA-tetiana-high", lang: "UK", name: "Тетяна", quality: "High (22kHz)", size: "114 MB" },
    VoiceMeta { id: "uk_UA-mykyta-high", lang: "UK", name: "Микита", quality: "High (22kHz)", size: "114 MB" },
    VoiceMeta { id: "uk_UA-oleksa-high", lang: "UK", name: "Олекса", quality: "High (22kHz)", size: "114 MB" },
    VoiceMeta {
        id: "uk_UA-ukrainian_tts-medium",
        lang: "UK",
        name: "Ukrainian TTS",
        quality: "Medium (22kHz)",
        size: "76 MB",
    },
    VoiceMeta { id: "uk_UA-lada-x_low", lang: "UK", name: "Лада", quality: "Low (16kHz)", size: "28 MB" },
];

/// Offered up to 0.51.0. Their licences do not suit a free program, so they are only shown to those
/// who have them.
pub const RETIRED_VOICES: [VoiceMeta; 2] = [
    VoiceMeta { id: "en_US-lessac-high", lang: "EN", name: "Lessac", quality: "High (22kHz)", size: "114 MB" },
    VoiceMeta { id: "en_US-ryan-high", lang: "EN", name: "Ryan", quality: "High (22kHz)", size: "121 MB" },
];

pub fn tts_voice_label(meta: &VoiceMeta, downloaded: bool) -> String {
    if downloaded {
        format!("[{}] {} \u{00b7} {}", meta.lang, meta.name, meta.quality)
    } else {
        format!("[{}] {} \u{00b7} {} \u{00b7} {}", meta.lang, meta.name, meta.quality, meta.size)
    }
}

pub const OPENAI_URL: &str = "https://api.openai.com/v1";
pub const DEEPSEEK_URL: &str = "https://api.deepseek.com/v1";

pub fn openai_preset_id(url: &str) -> &'static str {
    let lower = url.to_lowercase();
    if lower.contains("api.openai.com") {
        "openai"
    } else if lower.contains("api.deepseek.com") {
        "deepseek"
    } else {
        "custom"
    }
}

const FIAT_CHOICES: [(&str, &str); 31] = [
    ("USD", "US Dollar"),
    ("EUR", "Euro"),
    ("UAH", "Ukrainian Hryvnia"),
    ("GBP", "British Pound"),
    ("PLN", "Polish Zloty"),
    ("CHF", "Swiss Franc"),
    ("JPY", "Japanese Yen"),
    ("CAD", "Canadian Dollar"),
    ("AUD", "Australian Dollar"),
    ("CZK", "Czech Koruna"),
    ("SEK", "Swedish Krona"),
    ("NOK", "Norwegian Krone"),
    ("DKK", "Danish Krone"),
    ("HUF", "Hungarian Forint"),
    ("RON", "Romanian Leu"),
    ("TRY", "Turkish Lira"),
    ("CNY", "Chinese Yuan"),
    ("INR", "Indian Rupee"),
    ("BRL", "Brazilian Real"),
    ("MXN", "Mexican Peso"),
    ("KRW", "South Korean Won"),
    ("SGD", "Singapore Dollar"),
    ("HKD", "Hong Kong Dollar"),
    ("NZD", "New Zealand Dollar"),
    ("ILS", "Israeli New Shekel"),
    ("AED", "UAE Dirham"),
    ("SAR", "Saudi Riyal"),
    ("ZAR", "South African Rand"),
    ("THB", "Thai Baht"),
    ("MDL", "Moldovan Leu"),
    ("GEL", "Georgian Lari"),
];

const CRYPTO_CHOICES: [(&str, &str); 32] = [
    ("BTC", "Bitcoin"),
    ("ETH", "Ethereum"),
    ("SOL", "Solana"),
    ("BNB", "BNB"),
    ("XRP", "Ripple"),
    ("DOGE", "Dogecoin"),
    ("TON", "Toncoin"),
    ("USDT", "Tether"),
    ("USDC", "USD Coin"),
    ("ADA", "Cardano"),
    ("LTC", "Litecoin"),
    ("AVAX", "Avalanche"),
    ("DOT", "Polkadot"),
    ("LINK", "Chainlink"),
    ("TRX", "TRON"),
    ("SUI", "Sui"),
    ("SHIB", "Shiba Inu"),
    ("PEPE", "Pepe"),
    ("ARB", "Arbitrum"),
    ("OP", "Optimism"),
    ("ATOM", "Cosmos"),
    ("NEAR", "NEAR Protocol"),
    ("APT", "Aptos"),
    ("UNI", "Uniswap"),
    ("XLM", "Stellar"),
    ("BCH", "Bitcoin Cash"),
    ("XMR", "Monero"),
    ("AAVE", "Aave"),
    ("ALGO", "Algorand"),
    ("FIL", "Filecoin"),
    ("MATIC", "Polygon"),
    ("POL", "Polygon"),
];

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(v, l)| ((*v).to_string(), tr(l).to_string())).collect()
}

fn numbers(list: &[i32], current: i32, label: impl Fn(i32) -> String) -> Vec<(String, String)> {
    let mut all = list.to_vec();
    if !all.contains(&current) {
        all.push(current);
        all.sort_unstable();
    }
    all.into_iter().map(|n| (n.to_string(), label(n))).collect()
}

fn code_choices(list: &[(&str, &str)], current: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = list.iter().map(|(v, l)| ((*v).into(), format!("{v} \u{2014} {l}"))).collect();
    let cur = current.trim().to_uppercase();
    if !cur.is_empty() && !out.iter().any(|(v, _)| *v == cur) {
        out.insert(0, (cur.clone(), cur));
    }
    out
}

pub fn choices(id: Id, s: &Settings, cx: &Context) -> Vec<(String, String)> {
    match id {
        Id::Language => vec![("en".into(), "English".into()), ("uk".into(), "Українська".into())],
        Id::NewsLanguage => {
            let mut v = pairs(&[("app", "Match app")]);
            v.extend([("en".into(), "English".into()), ("uk".into(), "Українська".into())]);
            v
        }
        Id::Theme => pairs(&[("dark", "Dark"), ("light", "Light"), ("midnight", "Midnight")]),
        Id::BarMode => [("reserve", "Reserve space"), ("autohide", "Auto-hide")]
            .map(|(v, label)| (v.into(), tr(label).into()))
            .into(),
        Id::ClipboardPill => pairs(&[("all", "Everything"), ("files", "Screenshots and files"), ("off", "Off")]),
        Id::ClipboardKeep => pairs(&[("8h", "8 hours"), ("1d", "1 day"), ("7d", "7 days")]),
        Id::ShellMode => SHELL_MODES.iter().map(|(id, label, _)| ((*id).into(), tr(label).into())).collect(),
        Id::Provider => pairs(&PROVIDERS),
        Id::FallbackProvider => {
            pairs(&[("local", "Built-in (Qwen 1.5B)"), ("ollama", "Ollama"), ("lmstudio", "LM Studio")])
        }
        Id::HistoryLimit => numbers(&[10, 20, 50, 100, 200], s.chat_history_limit, |n| {
            if n == 50 {
                tr("50 (default)").to_string()
            } else {
                n.to_string()
            }
        }),
        Id::Microphone => {
            let devs: Vec<crate::voice::MicDevice> = cx
                .microphones
                .iter()
                .enumerate()
                .map(|(i, (id, name))| crate::voice::MicDevice {
                    id: id.clone(),
                    name: name.clone(),
                    is_default: i == 0,
                })
                .collect();
            crate::voice::mic_picker_choices(&devs, &s.input_device)
        }
        Id::SttEngine => pairs(&[("parakeet", "Fast"), ("whisper-turbo", "Accurate")]),
        Id::SttLanguage => {
            let mut v = pairs(&[("app", "Match app language"), ("auto", "Auto (EN + UK)")]);
            v.extend([("en".into(), "English".into()), ("uk".into(), "Українська".into())]);
            v
        }
        Id::TtsVoice => TTS_VOICES
            .iter()
            .chain(RETIRED_VOICES.iter().filter(|m| cx.downloaded_voices.iter().any(|v| v == m.id)))
            .map(|m| {
                let downloaded = cx.downloaded_voices.iter().any(|v| v == m.id);
                (m.id.to_string(), tts_voice_label(m, downloaded))
            })
            .collect(),
        Id::SpeakReplies => pairs(&[("always", "Always"), ("short", "Short only"), ("never", "Never")]),
        Id::PrivacyProvider => pairs(&[
            ("auto", "Automatic"),
            ("local", "Built-in model"),
            ("ollama", "Ollama"),
            ("lmstudio", "LM Studio"),
            ("regex", "Patterns only (no AI)"),
        ]),
        Id::KeepAudio => {
            let mut list = vec![7, 30, 365, 0];
            if !list.contains(&s.recorder_keep_audio_days) {
                list.push(s.recorder_keep_audio_days);
            }
            list.into_iter()
                .map(|n| {
                    let label = match n {
                        0 => tr("Never").to_string(),
                        7 => tr("After a week").to_string(),
                        30 => tr("After a month").to_string(),
                        365 => tr("After a year").to_string(),
                        n => tr("After {n} days").replace("{n}", &n.to_string()),
                    };
                    (n.to_string(), label)
                })
                .collect()
        }
        Id::CurrencyProvider => pairs(&[
            ("nbu", "NBU (National Bank of Ukraine)"),
            ("privat", "PrivatBank"),
            ("any", "ExchangeRate API (any pair)"),
        ]),
        Id::CurrencyBase => code_choices(&FIAT_CHOICES, &s.currency_base),
        Id::CurrencyQuote => code_choices(&FIAT_CHOICES, &s.currency_quote),
        Id::CryptoCoin => code_choices(&CRYPTO_CHOICES, &s.crypto_coin),
        Id::CryptoQuote => code_choices(&FIAT_CHOICES, &s.crypto_quote),
        _ => Vec::new(),
    }
}
