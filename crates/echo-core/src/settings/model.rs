use super::*;

model!(Settings {
    language: String = "en".into(),
    stt_language: String = "app".into(),
    news_language: String = "app".into(),
    privacy_anonymize: bool = false,
    privacy_provider: String = "auto".into(),
    privacy_preview: bool = true,
    privacy_restore_names: bool = true,
    recorder_call_prompt: bool = false,
    recorder_call_prompt_browsers: bool = false,
    recorder_call_auto_stop: bool = true,
    recorder_system_audio: bool = true,
    recorder_live: bool = true,
    recorder_max_minutes: i32 = 240,
    recorder_keep_audio_days: i32 = 0,
    recorder_consent_shown: bool = false,
    /// "You're using your ChatGPT plan" has been read.
    chatgpt_plan_seen: bool = false,
    recorder_anonymize: Option<bool> = None,
    ai_provider: String = "gemini".into(),
    gemini_model: String = "gemini-flash-lite-latest".into(),
    openai_model: String = "gpt-4o-mini".into(),
    openai_base_url: String = "https://api.openai.com/v1".into(),
    claude_model: String = "claude-3-5-sonnet-20241022".into(),
    claude_code_model: String = "sonnet".into(),
    chatgpt_model: String = String::new(),
    ollama_endpoint: String = "http://localhost:11434".into(),
    ollama_model: String = "qwen2.5:7b".into(),
    lmstudio_endpoint: String = "http://localhost:1234/v1".into(),
    lmstudio_model: String = "".into(),
    enable_offline_fallback: bool = true,
    fallback_provider: String = "local".into(),
    request_timeout_sec: i32 = 12,
    chat_history_limit: i32 = 50,
    voice_hotkey: String = "Ctrl+Space".into(),
    text_hotkey: String = "Alt+Space".into(),
    spotlight_compact: bool = false,
    tts_voice: String = "en_US-kristin-medium".into(),
    tts_speed: f64 = 1.0,
    speak_replies: String = "short".into(),
    open_chat_on_reply: bool = true,
    speak_short_max_chars: i32 = 32,
    stt_engine: String = "parakeet".into(),
    /// The engine asked for and not here yet; its download goes on at the next start.
    stt_download: String = String::new(),
    stt_model_path: String = String::new(),
    piper_path: String = String::new(),
    input_device_id: i32 = -1,
    input_device: String = String::new(),
    default_city: String = "Kyiv".into(),
    weather_units: String = "celsius".into(),
    currency_provider: String = "nbu".into(),
    currency_base: String = "USD".into(),
    currency_quote: String = "UAH".into(),
    currency_pairs: Vec<String> = strings(&["USD/UAH"]),
    crypto_coin: String = "BTC".into(),
    crypto_quote: String = "USD".into(),
    crypto_coins: Vec<String> = strings(&["BTC", "ETH", "SOL"]),
    project_roots: String = "d:\\dev".into(),
    preferred_ide: String = "antigravity".into(),
    voice_dir: String = String::new(),
    voice_enabled: bool = true,
    pill_volume: bool = true,
    setup_completed: bool = false,
    local_model_allow_cpu: bool = false,
    local_model_enabled: bool = true,
    simple_answers_local: bool = false,
    auto_update_enabled: bool = true,
    /// Empty = `update::flow::DEFAULT_URL`, so that a new default reaches everybody.
    update_server_url: String = String::new(),
    file_search_engine: String = "go".into(),
    enabled_home_widgets: Vec<String> = strings(&["filesearch", "timer", "weather", "news", "currency", "map", "hardware", "calculator", "projects", "ipcalc", "password", "sudoku"]),
    hub_name: String = String::new(),
    map_location: Option<crate::widgets::map::MapLocation> = None,
    hub_rates: crate::hub::RatesChoice = crate::hub::RatesChoice::default(),
    hub_player: crate::hub::PlayerChoice = crate::hub::PlayerChoice::default(),
    hub_cards_8a: Vec<crate::hub::Card> = crate::hub::defaults(),
    home_widgets_order: Vec<String> = strings(&["filesearch", "timer", "weather", "news", "currency", "map", "hardware", "calculator", "projects", "ipcalc", "password", "sudoku"]),
    enabled_companion_tabs: Vec<String> = strings(&["filesearch", "timer", "weather", "news", "currency", "map", "hardware", "calculator", "projects", "ipcalc", "password", "sudoku"]),
    widgets_left: Vec<String> = strings(&["calculator", "map", "sudoku"]),
    widgets_right: Vec<String> = strings(&["currency", "news", "weather"]),
    widgets_top: Vec<String> = strings(&["hardware", "ipcalc", "password"]),
    widgets_bottom: Vec<String> = strings(&["filesearch", "timer", "projects", "screen"]),
    widget_panel_mode: String = "2_sides".into(),
    widget_single_side: String = "right".into(),
    widget_display_style: String = "inside".into(),
    shell_mode: String = "assistant".into(),
    bar_layout: BarLayout = BarLayout::default(),
    airplane_prior: String = String::new(),
    window_width: i32 = 980,
    window_height: i32 = 700,
    theme: String = "dark".into(),
    follow_windows_theme: bool = true,
    window_scale: String = "100%".into(),
    remember_window_size: bool = true,
    seen_features: Vec<String> = Vec::new(),
    /// The default is what a file that cannot be read gives, so it stays off: `clip::intro` turns it on
    /// for new users.
    clipboard_history_enabled: bool = false,
    /// What was said about the switch above: `clip::intro`.
    clipboard_history_intro: String = String::new(),
    clipboard_history_keep: String = "1d".into(),
    clipboard_pill: String = "all".into(),
    clipboard_hotkey: String = "Win+V".into(),
    shelf_remove_after_drag: bool = false,
    /// One-time migration: the notifications widget was inserted into a saved bar layout.
    notifications_widget_added: bool = false,
}, Settings::validate);

impl Settings {
    pub fn should_run_local_model(&self, has_nvidia_gpu: bool) -> bool {
        self.local_model_enabled && (has_nvidia_gpu || self.local_model_allow_cpu)
    }

    pub(super) fn validate(&mut self, warnings: &mut Vec<Warning>) {
        crate::hub::normalize(&mut self.hub_cards_8a);
        self.hub_rates.normalize();
        self.hub_player.normalize();
        if let Some(migrated) = crate::music_player::take_bar_player(&mut self.bar_layout) {
            self.hub_player = migrated;
            self.hub_player.normalize();
        }
        if self
            .map_location
            .as_ref()
            .is_some_and(|p| !p.lat.is_finite() || !p.lon.is_finite() || p.lat.abs() > 90.0 || p.lon.abs() > 180.0)
        {
            self.map_location = None;
        }
        let defaults = Self::default();
        macro_rules! check {
            ($field:ident, $valid:expr) => {
                if !($valid) {
                    warnings.push(Warning::InvalidField { path: stringify!($field).into() });
                    self.$field = defaults.$field;
                }
            };
        }
        macro_rules! choices {
            ($field:ident, [$($value:literal),*]) => { check!($field, matches!(self.$field.as_str(), $($value)|*)); };
        }
        self.language = normalize_language(&self.language).unwrap_or_else(|| self.language.clone());
        choices!(language, ["en", "uk"]);
        for language in [&mut self.stt_language, &mut self.news_language] {
            *language = language.trim().to_lowercase();
            if *language == "ua" {
                *language = "uk".into();
            }
        }
        choices!(stt_language, ["app", "auto", "en", "uk"]);
        choices!(news_language, ["app", "en", "uk"]);
        choices!(privacy_provider, ["auto", "ollama", "lmstudio", "local", "regex"]);
        choices!(ai_provider, ["gemini", "openai", "claude", "claude_code", "chatgpt", "ollama", "lmstudio", "local"]);
        choices!(
            fallback_provider,
            ["gemini", "openai", "claude", "claude_code", "chatgpt", "ollama", "lmstudio", "local"]
        );
        choices!(clipboard_pill, ["all", "files", "off"]);
        choices!(clipboard_history_keep, ["8h", "1d", "7d"]);
        choices!(speak_replies, ["always", "short", "never"]);
        choices!(stt_engine, ["parakeet", "whisper-turbo"]);
        choices!(shell_mode, ["assistant", "bar", "assistant_bar"]);
        choices!(widget_panel_mode, ["1_side", "2_sides", "4_sides"]);
        choices!(widget_single_side, ["left", "right", "top", "bottom"]);
        choices!(widget_display_style, ["inside", "outside"]);
        self.weather_units = self.weather_units.trim().to_lowercase();
        if self.weather_units == "c" {
            self.weather_units = "celsius".into();
        } else if self.weather_units == "f" {
            self.weather_units = "fahrenheit".into();
        }
        choices!(weather_units, ["celsius", "fahrenheit"]);
        self.currency_provider = self.currency_provider.trim().to_lowercase();
        choices!(currency_provider, ["nbu", "privat", "any"]);
        for code in [&mut self.currency_base, &mut self.currency_quote, &mut self.crypto_coin, &mut self.crypto_quote] {
            *code = code.trim().to_uppercase();
        }
        let mut pairs = Vec::with_capacity(self.currency_pairs.len());
        let mut pairs_valid = !self.currency_pairs.is_empty();
        for raw in &self.currency_pairs {
            match normalize_pair(raw) {
                Some(pair) => {
                    if !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                }
                None => pairs_valid = false,
            }
        }
        if pairs_valid {
            self.currency_pairs = pairs;
        }
        check!(currency_pairs, pairs_valid);
        let mut coins = Vec::with_capacity(self.crypto_coins.len());
        let mut coins_valid = !self.crypto_coins.is_empty();
        for raw in &self.crypto_coins {
            let coin = raw.trim().to_uppercase();
            if is_currency_code(&coin) {
                if !coins.contains(&coin) {
                    coins.push(coin);
                }
            } else {
                coins_valid = false;
            }
        }
        if coins_valid {
            self.crypto_coins = coins;
        }
        check!(crypto_coins, coins_valid);
        self.theme = self.theme.trim().to_lowercase();
        check!(theme, theme::theme_by_id(&self.theme).is_some());
        check!(recorder_max_minutes, (5..=600).contains(&self.recorder_max_minutes));
        check!(recorder_keep_audio_days, (0..=3650).contains(&self.recorder_keep_audio_days));
        check!(request_timeout_sec, self.request_timeout_sec > 0);
        check!(chat_history_limit, matches!(self.chat_history_limit, 10 | 20 | 50 | 100 | 200));
        check!(tts_speed, self.tts_speed.is_finite() && self.tts_speed > 0.0);
        check!(speak_short_max_chars, self.speak_short_max_chars > 0);
        check!(input_device_id, self.input_device_id >= -1);
        check!(window_width, self.window_width > 0);
        check!(window_height, self.window_height > 0);
        // The Go app fixed these preferences while retaining their persisted names.
        check!(remember_window_size, self.remember_window_size);
        check!(privacy_restore_names, self.privacy_restore_names);
        check!(simple_answers_local, !self.simple_answers_local);
        check!(window_scale, self.window_scale == "100%");
        macro_rules! nonempty {
            ($($field:ident),*) => { $(check!($field, !self.$field.trim().is_empty());)* };
        }
        nonempty!(
            gemini_model,
            openai_model,
            openai_base_url,
            claude_model,
            ollama_endpoint,
            ollama_model,
            lmstudio_endpoint,
            voice_hotkey,
            text_hotkey,
            clipboard_hotkey,
            tts_voice,
            default_city,
            currency_base,
            currency_quote,
            crypto_coin,
            crypto_quote,
            file_search_engine
        );
        if crate::update::flow::is_old_default(&self.update_server_url) {
            self.update_server_url.clear();
        }
        self.bar_layout.validate(warnings);
    }
}

pub(super) fn normalize_language(language: &str) -> Option<String> {
    let value = language.trim().to_lowercase();
    if value.starts_with("uk") || matches!(value.as_str(), "ua" | "українська") {
        Some("uk".into())
    } else if value.starts_with("en") || value == "англійська" {
        Some("en".into())
    } else {
        None
    }
}

fn is_currency_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 10 && code.chars().all(|c| c.is_ascii_alphanumeric())
}

fn normalize_pair(raw: &str) -> Option<String> {
    let (base, quote) = raw.split_once('/')?;
    let base = base.trim().to_uppercase();
    let quote = quote.trim().to_uppercase();
    if is_currency_code(&base) && is_currency_code(&quote) {
        Some(format!("{base}/{quote}"))
    } else {
        None
    }
}
