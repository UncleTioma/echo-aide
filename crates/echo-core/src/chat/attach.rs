use crate::i18n::tr;
use std::path::Path;

pub const DEFAULT_PLACEHOLDER: &str = "Type a request, app name, or /command…";
pub const ATTACHMENTS_PLACEHOLDER: &str = "Ask anything about attached files or choose a quick action…";
pub const PLACEHOLDER_ROTATE_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentKind {
    Image,
    Pdf,
    Docx,
    Spreadsheet,
    Presentation,
    Other,
}

pub fn attachment_kind(name: &str, mime_type: &str) -> AttachmentKind {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "xlsx" | "csv" => AttachmentKind::Spreadsheet,
        "pptx" => AttachmentKind::Presentation,
        "pdf" => AttachmentKind::Pdf,
        "docx" | "doc" => AttachmentKind::Docx,
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "svg" => AttachmentKind::Image,
        _ if mime_type.trim().to_ascii_lowercase().starts_with("image/") => AttachmentKind::Image,
        _ => AttachmentKind::Other,
    }
}

pub fn is_image_attachment(name: &str, mime_type: &str) -> bool {
    attachment_kind(name, mime_type) == AttachmentKind::Image
}

pub fn format_size(bytes: i64) -> String {
    if bytes <= 0 {
        return String::new();
    }
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if bytes < 1024 * 1024 {
        return format!("{:.1} KB", bytes as f64 / 1024.0);
    }
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickAction {
    pub id: &'static str,
    pub label_key: &'static str,
    pub prompt_key: &'static str,
}

pub const QUICK_ACTIONS: [QuickAction; 3] = [
    QuickAction {
        id: "summary",
        label_key: "Quick summary",
        prompt_key: "Provide a brief structured summary (TL;DR) of key facts and conclusions from this document.",
    },
    QuickAction {
        id: "formulas",
        label_key: "Data analysis & formulas",
        prompt_key: "Analyze the structure and data. Suggest useful formulas (Excel/Math) and calculations based on columns and metrics.",
    },
    QuickAction {
        id: "keyfacts",
        label_key: "Key facts & tasks",
        prompt_key: "Extract key metrics, requirements, or the list of tasks/actions mentioned in the document.",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptIcon {
    Code,
    Globe,
    Coins,
    Weather,
    Calc,
    Terminal,
    Activity,
    Network,
    Zap,
    CheckSquare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExamplePrompt {
    pub label_key: &'static str,
    pub prompt_key: &'static str,
    pub icon: PromptIcon,
    pub color: u32,
}

pub const EXAMPLE_PROMPTS: [ExamplePrompt; 12] = [
    ExamplePrompt {
        label_key: "Python code",
        prompt_key: "Write a Python script for parsing JSON",
        icon: PromptIcon::Code,
        color: 0x6ee7b7,
    },
    ExamplePrompt {
        label_key: "DNS nslookup",
        prompt_key: "/nslookup github.com",
        icon: PromptIcon::Globe,
        color: 0x60a5fa,
    },
    ExamplePrompt {
        label_key: "Currency exchange",
        prompt_key: "How much is 100 USD in UAH?",
        icon: PromptIcon::Coins,
        color: 0xfbbf24,
    },
    ExamplePrompt {
        label_key: "3-day forecast",
        prompt_key: "What is the weather forecast for the next 3 days?",
        icon: PromptIcon::Weather,
        color: 0xfcd34d,
    },
    ExamplePrompt {
        label_key: "Weather in Kyiv",
        prompt_key: "Weather in Kyiv",
        icon: PromptIcon::Weather,
        color: 0xfbbf24,
    },
    ExamplePrompt {
        label_key: "Heron's formula",
        prompt_key: "Heron's formula for triangle area",
        icon: PromptIcon::Calc,
        color: 0x34d399,
    },
    ExamplePrompt {
        label_key: "Open browser",
        prompt_key: "/browser",
        icon: PromptIcon::Globe,
        color: 0x38bdf8,
    },
    ExamplePrompt {
        label_key: "Windows Terminal",
        prompt_key: "/wt",
        icon: PromptIcon::Terminal,
        color: 0xc084fc,
    },
    ExamplePrompt {
        label_key: "Ping google.com",
        prompt_key: "/ping google.com",
        icon: PromptIcon::Activity,
        color: 0xfb7185,
    },
    ExamplePrompt {
        label_key: "Network traceroute",
        prompt_key: "/tracert 1.1.1.1",
        icon: PromptIcon::Network,
        color: 0x818cf8,
    },
    ExamplePrompt {
        label_key: "Speed of light",
        prompt_key: "What is the speed of light in vacuum?",
        icon: PromptIcon::Zap,
        color: 0xfacc15,
    },
    ExamplePrompt {
        label_key: "Task plan",
        prompt_key: "Help me create a productive daily task plan",
        icon: PromptIcon::CheckSquare,
        color: 0x4ade80,
    },
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceholderRotator {
    index: usize,
}

impl PlaceholderRotator {
    pub fn new() -> Self {
        Self { index: 0 }
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn set_index(&mut self, index: usize) {
        self.index = index % (EXAMPLE_PROMPTS.len() + 1);
    }

    pub fn advance(&mut self) {
        self.index = (self.index + 1) % (EXAMPLE_PROMPTS.len() + 1);
    }

    pub fn reset(&mut self) {
        self.index = 0;
    }

    pub fn current_key(&self, has_attachments: bool) -> &'static str {
        if has_attachments {
            return ATTACHMENTS_PLACEHOLDER;
        }
        if self.index == 0 {
            return DEFAULT_PLACEHOLDER;
        }
        EXAMPLE_PROMPTS[(self.index - 1) % EXAMPLE_PROMPTS.len()].prompt_key
    }

    pub fn current_text(&self, has_attachments: bool) -> &'static str {
        tr(self.current_key(has_attachments))
    }

    pub fn can_tick(visible: bool, input_empty: bool, has_attachments: bool, occluded: bool) -> bool {
        visible && input_empty && !has_attachments && !occluded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn classifies_attachments_by_extension_and_mime() {
        assert_eq!(attachment_kind("screen-1.PNG", ""), AttachmentKind::Image);
        assert_eq!(attachment_kind("clipboard", "image/webp"), AttachmentKind::Image);
        assert_eq!(attachment_kind("budget.XLSX", ""), AttachmentKind::Spreadsheet);
        assert_eq!(attachment_kind("data.csv", ""), AttachmentKind::Spreadsheet);
        assert_eq!(attachment_kind("slides.pptx", ""), AttachmentKind::Presentation);
        assert_eq!(attachment_kind("report.pdf", ""), AttachmentKind::Pdf);
        assert_eq!(attachment_kind("contract.docx", ""), AttachmentKind::Docx);
        assert_eq!(attachment_kind("123.txt", "text/plain"), AttachmentKind::Other);
        assert!(is_image_attachment("photo.jpg", ""));
        assert!(!is_image_attachment("notes.txt", "text/plain"));
    }

    #[test]
    fn formats_attachment_sizes_like_old_echo() {
        assert_eq!(format_size(0), "");
        assert_eq!(format_size(-5), "");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(2 * 1024 * 1024 + 512 * 1024), "2.5 MB");
    }

    #[test]
    fn rotates_placeholder_and_overrides_when_files_attached() {
        let mut r = PlaceholderRotator::new();
        assert_eq!(r.current_key(false), DEFAULT_PLACEHOLDER);
        assert_eq!(r.current_key(true), ATTACHMENTS_PLACEHOLDER);

        for expected in EXAMPLE_PROMPTS {
            r.advance();
            assert_eq!(r.current_key(false), expected.prompt_key);
            assert_eq!(r.current_key(true), ATTACHMENTS_PLACEHOLDER);
        }

        r.advance();
        assert_eq!(r.current_key(false), DEFAULT_PLACEHOLDER);

        r.set_index(3);
        assert_eq!(r.index(), 3);
        r.reset();
        assert_eq!(r.index(), 0);
    }

    #[test]
    fn placeholder_ticks_only_while_visible_empty_and_unoccluded() {
        assert!(PlaceholderRotator::can_tick(true, true, false, false));
        assert!(!PlaceholderRotator::can_tick(false, true, false, false));
        assert!(!PlaceholderRotator::can_tick(true, false, false, false));
        assert!(!PlaceholderRotator::can_tick(true, true, true, false));
        assert!(!PlaceholderRotator::can_tick(true, true, false, true));
    }

    #[test]
    fn uk_catalog_covers_quick_actions_and_placeholders() {
        let uk = include_str!("../../i18n/uk.txt");
        assert!(crate::i18n::validate(uk).is_empty());
        let map: HashMap<&str, &str> = uk
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .collect();
        assert!(map.contains_key(DEFAULT_PLACEHOLDER));
        assert!(map.contains_key(ATTACHMENTS_PLACEHOLDER));
        assert!(map.contains_key("Quick actions"));
        assert!(map.contains_key("Remove attachment"));
        for act in QUICK_ACTIONS {
            assert!(map.contains_key(act.label_key), "missing uk: {}", act.label_key);
            assert!(map.contains_key(act.prompt_key), "missing uk: {}", act.prompt_key);
        }
        for prompt in EXAMPLE_PROMPTS {
            assert!(map.contains_key(prompt.label_key), "missing uk: {}", prompt.label_key);
            if !prompt.prompt_key.starts_with('/') {
                assert!(map.contains_key(prompt.prompt_key), "missing uk: {}", prompt.prompt_key);
            }
        }
    }
}
