#[path = "settings_form_choices.rs"]
mod choices_data;

use crate::i18n::{language, tr, Language};
use crate::keys::{Chord, ParseError, Trigger, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN};
use crate::settings::Settings;

pub use choices_data::{
    choices, openai_preset_id, tts_voice_label, VoiceMeta, DEEPSEEK_URL, OPENAI_URL, PROVIDERS, RETIRED_VOICES,
    SHELL_MODES, TTS_VOICES,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    General,
    Ai,
    Voice,
    Dictaphone,
    About,
}

impl Section {
    pub const ALL: [Section; 5] = [Section::General, Section::Ai, Section::Voice, Section::Dictaphone, Section::About];

    pub fn id(self) -> &'static str {
        ["general", "ai", "voice", "recorder", "about"][self as usize]
    }

    pub fn from_id(id: &str) -> Option<Section> {
        match id {
            "general" => Some(Section::General),
            "ai" => Some(Section::Ai),
            "voice" => Some(Section::Voice),
            "recorder" | "dictaphone" => Some(Section::Dictaphone),
            "about" => Some(Section::About),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        ["General", "AI", "Voice", "Recorder", "About"][self as usize]
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Section::General => "How to open Echo and work with it every day.",
            Section::Ai => "Connect your services once. Choose the model for a conversation right in chat.",
            Section::Voice => "How Echo hears you and speaks back.",
            Section::Dictaphone => "Recording, transcription, and what goes to the cloud.",
            Section::About => "Version, updates, and disk usage.",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Id {
    Theme,
    FollowWindows,
    Language,
    NewsLanguage,
    HubName,
    HubPlayer,
    ShellMode,
    BarMode,
    VoiceHotkey,
    TextHotkey,
    ClipboardHistory,
    ClipboardKeep,
    ClipboardHotkey,
    ClipboardPill,
    ClipboardClear,
    ShelfRemove,
    CurrencyProvider,
    CurrencyBase,
    CurrencyQuote,
    CryptoCoin,
    CryptoQuote,
    Autostart,
    PillVolume,
    Provider,
    Model,
    ApiKey,
    BaseUrl,
    Endpoint,
    LocalModel,
    LocalCpu,
    OfflineFallback,
    FallbackProvider,
    HistoryLimit,
    Microphone,
    SttEngine,
    SttLanguage,
    SttDownload,
    TtsVoice,
    TtsSpeed,
    SpeakReplies,
    ShortChars,
    OpenChat,
    VoiceDir,
    SystemAudio,
    LiveText,
    Anonymize,
    Preview,
    PrivacyProvider,
    KeepAudio,
    MaxMinutes,
    OpenRecordings,
    Version,
    CheckUpdates,
    AutoUpdate,
    ClearModels,
    Uninstall,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Toggle,
    Select,
    SearchSelect,
    Text,
    Number,
    Secret,
    Hotkey,
    Slider,
    Segmented,
    Button(&'static str),
    Info,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Row {
    pub id: Id,
    pub section: Section,
    pub label: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnusedStt {
    pub id: String,
    pub name: String,
    pub size: String,
    pub file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageSummary {
    pub models_bin_bytes: u64,
    pub recordings_bytes: u64,
    pub chats_settings_bytes: u64,
    pub unused_stt: Vec<UnusedStt>,
}

impl StorageSummary {
    pub fn total_bytes(&self) -> u64 {
        self.models_bin_bytes.saturating_add(self.recordings_bytes).saturating_add(self.chats_settings_bytes)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub microphones: Vec<(String, String)>,
    pub stt_ready: bool,
    pub has_nvidia_gpu: bool,
    pub stt_installed: [bool; 2],
    pub piper_ready: bool,
    pub downloaded_voices: Vec<String>,
    pub local_model_ready: bool,
    pub voice_dir_display: String,
    pub storage: StorageSummary,
    pub ides: Vec<(String, String)>,
}

/// GB always has two decimals: parts and totals then read on one scale, and a
/// download line keeps its width.
pub fn format_bytes(bytes: u64, uk: bool) -> String {
    let (gb, mb, kb, b) = if uk { ("ГБ", "МБ", "КБ", "Б") } else { ("GB", "MB", "KB", "B") };
    let localized = |text: String, unit: &str| {
        let text = if uk { text.replace('.', ",") } else { text };
        format!("{text} {unit}")
    };
    let one_decimal = |val: f64| {
        let rounded = (val * 10.0).round() / 10.0;
        if rounded.fract().abs() < 0.05 {
            format!("{rounded:.0}")
        } else {
            format!("{rounded:.1}")
        }
    };
    if bytes >= 1024_u64.pow(3) {
        localized(format!("{:.2}", bytes as f64 / 1024_f64.powi(3)), gb)
    } else if bytes >= 1024_u64.pow(2) {
        localized(one_decimal(bytes as f64 / 1024_f64.powi(2)), mb)
    } else if bytes >= 1024 {
        localized(one_decimal(bytes as f64 / 1024.0), kb)
    } else {
        format!("{bytes} {b}")
    }
}

pub fn format_bytes_auto(bytes: u64) -> String {
    format_bytes(bytes, language() == Language::Uk)
}

pub fn needs_key(provider: &str) -> bool {
    matches!(provider, "gemini" | "openai" | "claude")
}

pub const CLIPBOARD_HINT: &str =
    "Keeps what you copy on this computer, encrypted for your Windows account. What programs mark as private is not kept.";
pub const CLIPBOARD_KEY_HINT: &str = "Works while the history is on. Off, Win+V opens the history of Windows.";

pub const AUTO_UPDATE_HINT: &str = "Echo asks the server about once an hour and installs nothing by itself.";

pub const BAR_MODE_HINT: &str =
    "Reserve space keeps windows off the bar. Auto-hide shows it when the pointer touches the screen edge.";

pub fn rows(s: &Settings, cx: &Context) -> Vec<Row> {
    use Id::*;
    use Kind::*;
    let mut out = Vec::new();
    let mut add = |section, id, kind, label, hint| out.push(Row { id, section, label, hint, kind });

    let g = Section::General;
    add(g, HubName, Text, "Your name", "Leave empty to use your Windows account name.");
    add(
        g,
        HubPlayer,
        Button("Change…"),
        "Player",
        "Music player opened from the bar and the Hub's \"Now playing\" card.",
    );
    add(g, Theme, Select, "Echo theme", "Applies to the Echo window and Echo Bar.");
    add(
        g,
        FollowWindows,
        Toggle,
        "Follow Windows theme",
        "Automatically switches between Dark and Light to match your Windows theme. Choosing a theme below turns this off.",
    );
    add(g, Language, Segmented, "Interface language", "Changes app UI, voice prompts, and command responses.");
    add(
        g,
        NewsLanguage,
        Segmented,
        "News sources",
        "Choose English or Ukrainian news feeds, or match the interface language.",
    );
    add(g, ShellMode, Select, "Mode", "");
    // The one bar setting the owner wants here; only modes with a bar have it.
    if crate::shell_mode::ShellMode::parse(&s.shell_mode).surfaces().bar {
        add(g, BarMode, Segmented, "Bar behaviour", BAR_MODE_HINT);
    }
    add(g, VoiceHotkey, Hotkey, "Talk to Echo", "Hold or press to start listening");
    add(g, TextHotkey, Hotkey, "Type to Echo", "Open text input window");
    add(g, ClipboardHistory, Toggle, "Clipboard history", CLIPBOARD_HINT);
    if s.clipboard_history_enabled {
        add(g, ClipboardKeep, Segmented, "Keep copied entries", "Pinned entries stay until you delete them.");
        add(
            g,
            ClipboardPill,
            Segmented,
            "Show what I copy on the pill",
            "For a few seconds: drag it on, or point at it for more",
        );
        add(g, ClipboardHotkey, Hotkey, "Open the history", CLIPBOARD_KEY_HINT);
    }
    add(g, ClipboardClear, Button("Delete…"), "Delete the clipboard history", "Everything stored, pinned entries too");
    add(g, ShelfRemove, Toggle, "Remove from the shelf after dragging out", "Your files are never moved or deleted");
    add(g, CurrencyProvider, Select, "Currency provider", "Rate source for the currency converter and bar widget.");
    add(
        g,
        CurrencyBase,
        SearchSelect,
        "Currency pair",
        "Base and quote ISO codes for the bar widget (e.g. USD / UAH, EUR / USD).",
    );
    add(g, CryptoCoin, SearchSelect, "Crypto pair", "Coin and quote currency for the crypto bar widget (CoinGecko).");
    add(g, Autostart, Toggle, "Launch with Windows", "Echo starts in the background after you sign in");
    add(g, PillVolume, Toggle, "Show volume in the pill (hide the Windows flyout)", "");

    let a = Section::Ai;
    add(a, Provider, Select, "Default response service", "Synced with the model selector pill in chat");
    add(
        a,
        OfflineFallback,
        Toggle,
        "Work offline",
        "When internet or primary quota is unavailable, the built-in local model responds instead.",
    );
    add(
        a,
        HistoryLimit,
        Select,
        "Chat history context",
        "Number of recent messages sent to the model (default 50). Longer histories use more tokens and may be trimmed automatically due to provider or local model limits.",
    );
    add(a, FallbackProvider, Select, "Fallback model", "");
    add(a, LocalCpu, Toggle, "Run built-in model without GPU", "Runs on CPU, slower: a few seconds per reply");

    let v = Section::Voice;
    if !cx.stt_ready {
        add(v, SttDownload, Button("Download"), "The speech model is not downloaded yet", "");
    }
    add(v, Microphone, Select, "Microphone", "");
    add(v, SttEngine, Segmented, "Speech recognition", "");
    add(v, SttLanguage, Select, "Recognition language", "Parakeet supports automatic bilingual EN + UK detection.");
    add(v, TtsVoice, Select, "Voice", "");
    add(v, TtsSpeed, Slider, "Speech speed", "");
    add(v, SpeakReplies, Segmented, "Speak replies", "Timers and workflows always speak");
    add(v, ShortChars, Number, "Short reply length", "");
    add(v, OpenChat, Toggle, "Open chat when Echo replies", "");
    add(v, VoiceDir, Button("Change…"), "Voice models folder", "");

    let d = Section::Dictaphone;
    add(d, SystemAudio, Toggle, "Record PC audio", "Separate \"Speaker\" track alongside your microphone");
    add(d, LiveText, Toggle, "Live transcript", "Transcript appears as you record");
    add(
        d,
        Anonymize,
        Toggle,
        "Anonymize before sending to cloud",
        "Names, phones, and addresses are replaced locally and restored in replies",
    );
    add(d, Preview, Toggle, "Preview text before sending", "Review redacted text before each request");
    add(d, PrivacyProvider, Select, "Anonymization engine", "");
    add(d, KeepAudio, Select, "Delete old audio", "Applies only to audio files");
    add(d, OpenRecordings, Button("Open folder"), "Recordings", "");
    add(d, MaxMinutes, Number, "Max recording length", "Recording stops automatically after this limit");

    let b = Section::About;
    add(b, Version, Info, "Version", "");
    add(b, CheckUpdates, Button("Check for updates"), "Check for updates", "");
    add(b, AutoUpdate, Toggle, "Check for updates automatically", AUTO_UPDATE_HINT);
    add(
        b,
        ClearModels,
        Button("Clear…"),
        "Clear all models",
        "Voice and local models will need to be downloaded again. Settings and chats remain",
    );
    add(b, Uninstall, Button("Uninstall…"), "Uninstall Echo Aide", "Remove the application and its local data");
    out
}

pub fn search(rows: &[Row], query: &str) -> Vec<Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    rows.iter()
        .filter(|r| {
            let text = [r.section.title(), r.label, r.hint]
                .map(|k| if k.is_empty() { String::new() } else { format!("{k} {}", tr(k)) })
                .join(" ")
                .to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .copied()
        .collect()
}

pub fn model_field(s: &Settings) -> Option<&String> {
    Some(match s.ai_provider.as_str() {
        "gemini" => &s.gemini_model,
        "openai" => &s.openai_model,
        "claude" => &s.claude_model,
        "claude_code" => &s.claude_code_model,
        "chatgpt" => &s.chatgpt_model,
        "ollama" => &s.ollama_model,
        "lmstudio" => &s.lmstudio_model,
        _ => return None,
    })
}

pub fn value(id: Id, s: &Settings) -> String {
    match id {
        Id::HubName => s.hub_name.clone(),
        Id::HubPlayer => crate::hub::player_choice_name(&s.hub_player),
        Id::Language => s.language.clone(),
        Id::NewsLanguage => s.news_language.clone(),
        Id::Theme => s.theme.clone(),
        Id::ShellMode => s.shell_mode.clone(),
        Id::BarMode => crate::bar_mode::BarMode::parse(&s.bar_layout.mode).as_str().into(),
        Id::TextHotkey => s.text_hotkey.clone(),
        Id::VoiceHotkey => s.voice_hotkey.clone(),
        Id::ClipboardHotkey => s.clipboard_hotkey.clone(),
        Id::ClipboardKeep => s.clipboard_history_keep.clone(),
        Id::ClipboardPill => s.clipboard_pill.clone(),
        Id::Provider => s.ai_provider.clone(),
        Id::Model => model_field(s).cloned().unwrap_or_default(),
        Id::BaseUrl => s.openai_base_url.clone(),
        Id::Endpoint if s.ai_provider == "lmstudio" => s.lmstudio_endpoint.clone(),
        Id::Endpoint => s.ollama_endpoint.clone(),
        Id::FallbackProvider => s.fallback_provider.clone(),
        Id::HistoryLimit => s.chat_history_limit.to_string(),
        Id::Microphone => s.input_device.clone(),
        Id::SttEngine => s.stt_engine.clone(),
        Id::SttLanguage => s.stt_language.clone(),
        Id::TtsVoice => s.tts_voice.clone(),
        Id::TtsSpeed => format!("{:.2}", s.tts_speed),
        Id::SpeakReplies => s.speak_replies.clone(),
        Id::ShortChars => s.speak_short_max_chars.to_string(),
        Id::PrivacyProvider => s.privacy_provider.clone(),
        Id::KeepAudio => s.recorder_keep_audio_days.to_string(),
        Id::MaxMinutes => s.recorder_max_minutes.to_string(),
        Id::CurrencyProvider => s.currency_provider.clone(),
        Id::CurrencyBase => s.currency_base.clone(),
        Id::CurrencyQuote => s.currency_quote.clone(),
        Id::CryptoCoin => s.crypto_coin.clone(),
        Id::CryptoQuote => s.crypto_quote.clone(),
        _ => String::new(),
    }
}

pub fn set_value(id: Id, s: &mut Settings, v: &str) {
    let v = v.trim().to_string();
    let int = |old: i32| v.parse().unwrap_or(old);
    match id {
        Id::HubName => s.hub_name = v,
        Id::Language => s.language = v,
        Id::NewsLanguage => s.news_language = v,
        Id::Theme => {
            s.theme = v;
            s.follow_windows_theme = false;
        }
        Id::ShellMode => s.shell_mode = v,
        Id::BarMode => s.bar_layout.mode = crate::bar_mode::BarMode::parse(&v).as_str().into(),
        Id::TextHotkey => s.text_hotkey = v,
        Id::VoiceHotkey => s.voice_hotkey = v,
        Id::ClipboardHotkey => s.clipboard_hotkey = v,
        Id::ClipboardKeep => s.clipboard_history_keep = v,
        Id::ClipboardPill => s.clipboard_pill = v,
        Id::Provider => s.ai_provider = v,
        Id::Model => match s.ai_provider.as_str() {
            "gemini" => s.gemini_model = v,
            "openai" => s.openai_model = v,
            "claude" => s.claude_model = v,
            "claude_code" => s.claude_code_model = v,
            "chatgpt" => s.chatgpt_model = v,
            "ollama" => s.ollama_model = v,
            "lmstudio" => s.lmstudio_model = v,
            _ => {}
        },
        Id::BaseUrl => s.openai_base_url = v,
        Id::Endpoint if s.ai_provider == "lmstudio" => s.lmstudio_endpoint = v,
        Id::Endpoint => s.ollama_endpoint = v,
        Id::FallbackProvider => s.fallback_provider = v,
        Id::HistoryLimit => s.chat_history_limit = int(s.chat_history_limit),
        Id::Microphone => {
            s.input_device = v;
            s.input_device_id = -1;
        }
        Id::SttEngine => s.stt_engine = v,
        Id::SttLanguage => s.stt_language = v,
        Id::TtsVoice => s.tts_voice = v,
        Id::TtsSpeed => {
            if let Ok(parsed) = v.parse::<f64>() {
                if parsed.is_finite() {
                    s.tts_speed = ((parsed * 100.0).round() / 100.0).clamp(0.8, 1.5);
                }
            }
        }
        Id::SpeakReplies => s.speak_replies = v,
        Id::ShortChars => s.speak_short_max_chars = int(s.speak_short_max_chars).max(1),
        Id::PrivacyProvider => s.privacy_provider = v,
        Id::KeepAudio => s.recorder_keep_audio_days = int(s.recorder_keep_audio_days),
        Id::MaxMinutes => s.recorder_max_minutes = int(s.recorder_max_minutes).clamp(5, 600),
        Id::CurrencyProvider => s.currency_provider = v,
        Id::CurrencyBase if !v.is_empty() => s.currency_base = v.to_uppercase(),
        Id::CurrencyQuote if !v.is_empty() => s.currency_quote = v.to_uppercase(),
        Id::CryptoCoin if !v.is_empty() => s.crypto_coin = v.to_uppercase(),
        Id::CryptoQuote if !v.is_empty() => s.crypto_quote = v.to_uppercase(),
        _ => {}
    }
}

pub fn toggle_field(id: Id, s: &mut Settings) -> Option<&mut bool> {
    Some(match id {
        Id::FollowWindows => &mut s.follow_windows_theme,
        Id::PillVolume => &mut s.pill_volume,
        Id::ClipboardHistory => &mut s.clipboard_history_enabled,
        Id::ShelfRemove => &mut s.shelf_remove_after_drag,
        Id::OfflineFallback => &mut s.enable_offline_fallback,
        Id::LocalModel => &mut s.local_model_enabled,
        Id::LocalCpu => &mut s.local_model_allow_cpu,
        Id::OpenChat => &mut s.open_chat_on_reply,
        Id::SystemAudio => &mut s.recorder_system_audio,
        Id::LiveText => &mut s.recorder_live,
        Id::Anonymize => &mut s.privacy_anonymize,
        Id::Preview => &mut s.privacy_preview,
        Id::AutoUpdate => &mut s.auto_update_enabled,
        _ => return None,
    })
}

pub fn set_offline_mode(s: &mut Settings, on: bool) {
    s.local_model_enabled = on;
    s.enable_offline_fallback = on;
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Capture {
    Wait,
    Cancel,
    Set(String),
    Rejected(ParseError),
}

pub fn capture_hotkey(vk: u16, mods: u8) -> Capture {
    if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
        return Capture::Wait;
    }
    let mods = mods & (MOD_WIN | MOD_CTRL | MOD_ALT | MOD_SHIFT);
    match vk {
        0x1B if mods == 0 => Capture::Cancel,
        0x08 | 0x2E if mods == 0 => Capture::Set("off".into()),
        _ => {
            let text = Trigger::Chord(Chord { mods, key: vk }).to_string();
            match Trigger::parse(&text) {
                Ok(_) => Capture::Set(text),
                Err(e) => Capture::Rejected(e),
            }
        }
    }
}

pub fn hotkeys_conflict(a: &str, b: &str) -> bool {
    match (Trigger::parse(a), Trigger::parse(b)) {
        (Ok(ta), Ok(tb)) => ta != Trigger::Off && ta == tb,
        _ => false,
    }
}
