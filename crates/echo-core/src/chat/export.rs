//! What `/export` writes: the markdown of one answer or of a whole chat, and its file name.

use super::ChatMessage;
use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Docx,
    Markdown,
    Text,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Docx => "docx",
            Format::Markdown => "md",
            Format::Text => "txt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub format: Format,
    /// The whole chat, not only the last answer.
    pub all: bool,
}

/// `/export [docx|md|txt] [all]`; `None` when the line is something else.
pub fn parse_command(line: &str) -> Option<Request> {
    let mut words = line.split_whitespace();
    if !matches!(words.next()?.to_lowercase().as_str(), "/export" | "/експорт") {
        return None;
    }
    let mut request = Request { format: Format::Docx, all: false };
    for word in words {
        match word.to_lowercase().as_str() {
            "docx" | "word" => request.format = Format::Docx,
            "md" | "markdown" => request.format = Format::Markdown,
            "txt" | "text" => request.format = Format::Text,
            "all" | "chat" | "все" | "чат" => request.all = true,
            _ => return None,
        }
    }
    Some(request)
}

/// Widget and error messages are not part of a document.
fn exported(m: &&ChatMessage) -> bool {
    m.kind != "widget" && m.kind != "error" && !m.content.trim().is_empty()
}

/// `None` when there is nothing to write.
pub fn markdown<'a>(messages: impl Iterator<Item = &'a ChatMessage>, all: bool) -> Option<String> {
    let messages: Vec<&ChatMessage> = messages.filter(exported).collect();
    if !all {
        return messages.iter().rev().find(|m| m.role == "assistant").map(|m| m.content.trim().to_owned());
    }
    let blocks: Vec<String> = messages
        .iter()
        .map(|m| {
            let who = if m.role == "user" { tr("You") } else { tr("Echo") };
            format!("## {who}\n\n{}", m.content.trim())
        })
        .collect();
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

/// A file name Windows accepts, from a chat title.
pub fn file_stem(title: &str) -> String {
    let clean: String =
        title.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).take(60).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_end_matches('.').trim();
    // The prefix also keeps reserved device names (CON, NUL) out.
    if clean.is_empty() {
        "Echo".into()
    } else {
        format!("Echo - {clean}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, content: &str, kind: &str) -> ChatMessage {
        ChatMessage { role: role.into(), content: content.into(), kind: kind.into(), ..Default::default() }
    }

    #[test]
    fn commands() {
        assert_eq!(parse_command("/export"), Some(Request { format: Format::Docx, all: false }));
        assert_eq!(parse_command("/export md all"), Some(Request { format: Format::Markdown, all: true }));
        assert_eq!(parse_command("/export the data"), None);
        assert_eq!(parse_command("/exports"), None);
    }

    #[test]
    fn last_answer_or_whole_chat() {
        let chat = [
            message("user", "q", "text"),
            message("assistant", "a1", "text"),
            message("assistant", "{}", "widget"),
            message("assistant", "boom", "error"),
        ];
        assert_eq!(markdown(chat.iter(), false).as_deref(), Some("a1"));
        let all = markdown(chat.iter(), true).unwrap_or_default();
        assert!(all.contains("q") && all.contains("a1") && !all.contains("boom") && !all.contains("{}"));
        assert_eq!(markdown([].iter(), true), None);
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(file_stem("a/b: c?."), "Echo - a b c");
        assert_eq!(file_stem("///"), "Echo");
    }
}
