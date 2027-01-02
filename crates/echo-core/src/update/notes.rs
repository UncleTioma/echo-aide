use super::desk::Status;
use crate::i18n::Language;

const EN: &str = include_str!("../../../../RELEASE_NOTES.md");
const UK: &str = include_str!("../../../../RELEASE_NOTES.uk.md");

pub fn extract_section<'a>(markdown: &'a str, version: &str) -> Option<&'a str> {
    let version = version.trim();
    if version.is_empty() {
        return None;
    }
    let markdown = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let mut body_start = None;
    let mut pos = 0usize;
    for raw_line in markdown.split_inclusive('\n') {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let next_pos = pos + raw_line.len();
        match body_start {
            None => {
                if is_version_heading(line, version) {
                    body_start = Some(next_pos);
                }
            }
            Some(start) => {
                if is_any_section_heading(line) {
                    let section = markdown[start..pos].trim();
                    return (!section.is_empty()).then_some(section);
                }
            }
        }
        pos = next_pos;
    }
    let start = body_start?;
    let section = markdown[start..].trim();
    (!section.is_empty()).then_some(section)
}

fn is_any_section_heading(line: &str) -> bool {
    line.strip_prefix("##").is_some_and(|rest| rest.trim_start().starts_with('['))
}

fn is_version_heading(line: &str, version: &str) -> bool {
    let Some(rest) = line.strip_prefix("##").and_then(|s| s.trim_start().strip_prefix('[')) else {
        return false;
    };
    let rest = rest.strip_prefix('v').unwrap_or(rest);
    let Some(after) = rest.strip_prefix(version) else {
        return false;
    };
    let Some(tail) = after.strip_prefix(']') else {
        return false;
    };
    tail.is_empty() || tail.starts_with(|c: char| c.is_whitespace() || c == '-')
}

pub fn release_notes(version: &str, lang: Language) -> Option<&'static str> {
    match lang {
        Language::En => extract_section(EN, version),
        Language::Uk => extract_section(UK, version),
    }
}

pub fn fallback_notes(version: &str, lang: Language) -> Option<&'static str> {
    match lang {
        Language::En => extract_section(EN, version),
        Language::Uk => extract_section(UK, version).or_else(|| extract_section(EN, version)),
    }
}

pub fn installed_notes<'a>(status: &'a Status, running_version: &str, lang: Language) -> Option<&'a str> {
    let code = match lang {
        Language::En => "en",
        Language::Uk => "uk",
    };
    if let Some(saved) = status.installed.as_ref().map(|m| m.notes_for_lang(code).trim()).filter(|s| !s.is_empty()) {
        return Some(saved);
    }
    fallback_notes(running_version, lang)
}

pub fn has_whats_new(status: &Status, running_version: &str, lang: Language) -> bool {
    status.offer.is_some() || status.installed.is_some() || fallback_notes(running_version, lang).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::UpdateManifest;

    #[test]
    fn extracts_section_with_lf_and_crlf_for_both_languages() {
        let en_lf = concat!(
            "# Release notes\n\n## [0.53.0] - 2027-01-01\n\n- First item\n- Second item\n\n",
            "## [0.52.0] - 2026-12-30\n\n- Older\n",
        );
        let en_crlf = en_lf.replace('\n', "\r\n");
        assert_eq!(extract_section(en_lf, "0.53.0"), Some("- First item\n- Second item"));
        assert_eq!(extract_section(&en_crlf, "0.53.0"), Some("- First item\r\n- Second item"));
        assert_eq!(extract_section(en_lf, "0.52.0"), Some("- Older"));
        assert_eq!(extract_section(&en_crlf, "0.52.0"), Some("- Older"));

        let uk_lf = concat!(
            "# Нотатки\n\n## [0.53.0] - 2027-01-01\n\n- Перший пункт\n- Другий пункт\n\n",
            "## [0.52.0] - 2026-12-30\n\n- Старіше\n",
        );
        let uk_crlf = uk_lf.replace('\n', "\r\n");
        assert_eq!(extract_section(uk_lf, "0.53.0"), Some("- Перший пункт\n- Другий пункт"));
        assert_eq!(extract_section(&uk_crlf, "0.53.0"), Some("- Перший пункт\r\n- Другий пункт"));
    }

    #[test]
    fn handles_missing_empty_and_similar_versions() {
        let md = concat!(
            "## [0.53.0-rc1] - 2027-01-01\n\n- RC\n\n",
            "## [0.53.0] - 2027-01-01\n\n### Subheading\n- Body\n\n",
            "## [0.52.0] - 2026-12-30\n\n",
            "## [0.51.0] - 2026-12-29\n- End",
        );
        assert_eq!(extract_section(md, "0.53.0"), Some("### Subheading\n- Body"));
        assert_eq!(extract_section(md, "0.53.0-rc1"), Some("- RC"));
        assert_eq!(extract_section(md, "0.52.0"), None);
        assert_eq!(extract_section(md, "0.51.0"), Some("- End"));
        assert_eq!(extract_section(md, "0.53"), None);
        assert_eq!(extract_section(md, ""), None);
    }

    #[test]
    fn both_release_notes_files_have_current_package_version() {
        let version = env!("CARGO_PKG_VERSION");
        let en = release_notes(version, Language::En).expect("RELEASE_NOTES.md missing current version");
        let uk = release_notes(version, Language::Uk).expect("RELEASE_NOTES.uk.md missing current version");
        assert!(!en.trim().is_empty());
        assert!(!uk.trim().is_empty());
        assert_ne!(en, uk);
    }

    #[test]
    fn saved_server_notes_keep_priority_and_unknown_version_stays_empty() {
        let version = env!("CARGO_PKG_VERSION");
        let empty_status = Status::default();
        assert_eq!(installed_notes(&empty_status, version, Language::En), release_notes(version, Language::En));
        assert_eq!(installed_notes(&empty_status, version, Language::Uk), release_notes(version, Language::Uk));
        assert_eq!(installed_notes(&empty_status, "0.0.0", Language::En), None);
        assert_eq!(installed_notes(&empty_status, "0.0.0", Language::Uk), None);
        assert!(has_whats_new(&empty_status, version, Language::En));
        assert!(!has_whats_new(&empty_status, "0.0.0", Language::En));

        let with_server = Status {
            installed: Some(UpdateManifest {
                version: version.into(),
                notes: "- Server EN".into(),
                notes_uk: Some("- Сервер UK".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(installed_notes(&with_server, version, Language::En), Some("- Server EN"));
        assert_eq!(installed_notes(&with_server, version, Language::Uk), Some("- Сервер UK"));

        let empty_server = Status {
            installed: Some(UpdateManifest { version: version.into(), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(installed_notes(&empty_server, version, Language::En), release_notes(version, Language::En));
    }
}
