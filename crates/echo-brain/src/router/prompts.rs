use echo_core::i18n::Language;
use std::time::{SystemTime, UNIX_EPOCH};

pub const NO_TOOLS_INSTRUCTION_UK: &str = " Інструментів у тебе немає: ти не можеш виконувати дії на комп'ютері (ставити таймери, відкривати програми й сайти, шукати в інтернеті) і не маєш доступу до інтернету. Не стверджуй, що виконав дію, і не вигадуй посилань: чесно скажи, що не можеш цього зробити, і порадь коротку команду або запит. Якщо не впевнений у факті, так і скажи.";

pub const NO_TOOLS_INSTRUCTION_EN: &str = " You have no tools: you cannot perform computer actions (setting timers, opening apps or websites, searching the web) and you have no internet access. Do not claim you ran an action or invent links: honestly say you cannot do that and suggest a short command or query. If unsure of a fact, say so.";

pub fn pick<'a>(lang: Language, en: &'a str, uk: &'a str) -> &'a str {
    match lang {
        Language::Uk => uk,
        Language::En => en,
    }
}

pub fn system_instruction(now: &str, lang: Language) -> String {
    match lang {
        Language::Uk => format!(
            "Ти Ехо, асистент для Windows. Дата: {now}. Викликай інструмент лише якщо запит прямо відповідає йому. Інакше коротко й корисно відповідай українською."
        ),
        Language::En => format!(
            "You are Echo, a Windows assistant. Date: {now}. Only call a tool if the request directly matches it. Otherwise reply concisely and helpfully in English (matching the user's language if they write in another language)."
        ),
    }
}

pub fn no_tools_instruction(lang: Language) -> &'static str {
    match lang {
        Language::Uk => NO_TOOLS_INSTRUCTION_UK,
        Language::En => NO_TOOLS_INSTRUCTION_EN,
    }
}

pub fn title_prompt(lang: Language, prompt: &str) -> String {
    match lang {
        Language::Uk => format!(
            "Сформулюй дуже коротку назву (2-4 слова, до 30 символів) українською для діалогу за першим запитом: {prompt:?}. Напиши ТІЛЬКИ назву без лапок і крапки."
        ),
        Language::En => format!(
            "Write a very short title (2-4 words, up to 30 chars) for a conversation starting with: {prompt:?}. Output ONLY the title without quotes or a period."
        ),
    }
}

pub fn clean_generated_title(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches(|c: char| {
        matches!(c, ' ' | '\t' | '\r' | '\n' | '"' | '\'' | '«' | '»' | '`' | '.')
    });
    if trimmed.is_empty() {
        return None;
    }
    let truncated: String = trimmed.chars().take(35).collect();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

pub fn current_prompt_date_utc() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format_prompt_date_utc(secs)
}

pub fn format_prompt_date_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    let weekday = match (days + 4).rem_euclid(7) {
        0 => "Sunday",
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        _ => "Saturday",
    };
    format!("{y:04}-{m:02}-{d:02}, {weekday}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}
