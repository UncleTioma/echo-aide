//! Pure form model, presets, validation and safety checks for creating/editing aliases and workflows.

use std::sync::LazyLock;

use regex::Regex;

use crate::i18n::{tr, trn, Language};

fn pick(lang: Language, en: &str, uk: &str) -> String {
    if lang == Language::Uk { uk } else { en }.to_string()
}
use crate::projects::IdeFound;
use crate::slash::{AppItem, ProjectItem, SlashCommand};
use crate::textbox::TextBox;
use crate::workflows::{
    is_valid_alias, valid_workflow_icon, workflow_alias_taken, StepType, WorkflowAlias, WorkflowStep,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FormMode {
    /// Chat dropdown style (`AliasPopupForm`): Name + Command row, collapsible steps and options, Test button.
    Alias,
    /// Bar popup style (`AliasesWorkflowForm`): stacked fields, icon upload + 13-col gallery, expanded steps.
    #[default]
    Workflow,
}

pub const STEP_TYPES: [StepType; 10] = [
    StepType::App,
    StepType::Url,
    StepType::Folder,
    StepType::Project,
    StepType::Command,
    StepType::EchoCmd,
    StepType::Speak,
    StepType::SysAction,
    StepType::Confirm,
    StepType::Delay,
];

pub const STEP_SELECT_TYPES: [StepType; 10] = [
    StepType::App,
    StepType::EchoCmd,
    StepType::Folder,
    StepType::Speak,
    StepType::SysAction,
    StepType::Confirm,
    StepType::Url,
    StepType::Project,
    StepType::Command,
    StepType::Delay,
];

pub const SYS_ACTION_PRESETS: [(&str, &str); 7] = [
    ("lock", "🔒 Lock workstation"),
    ("taskmgr", "📊 Task Manager"),
    ("settings:network", "🌐 Windows Settings: Network & Internet"),
    ("settings:sound", "🔊 Windows Settings: Sound"),
    ("settings:display", "🖥️ Windows Settings: Display"),
    ("settings:apps", "📦 Windows Settings: Installed apps"),
    ("settings:bluetooth", "📶 Windows Settings: Bluetooth & devices"),
];

pub const COMMAND_PRESETS: [&str; 5] = [
    "docker compose up -d",
    "docker compose down",
    "git pull",
    "npm run dev",
    "make run",
];

pub const DEFAULT_IDES: [(&str, &str); 3] = [
    ("antigravity", "Antigravity"),
    ("code", "VS Code"),
    ("cursor", "Cursor"),
];

/// Preset icon ids and English labels (same order and ids as old `PRESET_ICONS`).
pub const PRESET_ICONS: [(&str, &str); 38] = [
    ("app_window", "Application"),
    ("monitor", "Monitor"),
    ("code", "Code"),
    ("terminal", "Terminal"),
    ("git_branch", "Git branch"),
    ("database", "Database"),
    ("wrench", "Tools"),
    ("globe", "Internet"),
    ("cloud", "Cloud"),
    ("search", "Search"),
    ("bookmark", "Bookmark"),
    ("folder", "Folder"),
    ("file_text", "Document"),
    ("music", "Music"),
    ("video", "Video"),
    ("image", "Image"),
    ("camera", "Camera"),
    ("headphones", "Headphones"),
    ("mail", "Mail"),
    ("message", "Chat"),
    ("bell", "Notifications"),
    ("settings", "Settings"),
    ("power", "Power"),
    ("lock", "Lock"),
    ("trash", "Recycle Bin"),
    ("calendar", "Calendar"),
    ("note", "Notes"),
    ("clock", "Clock"),
    ("briefcase", "Work"),
    ("gamepad", "Games"),
    ("rocket", "Rocket"),
    ("sun", "Sun"),
    ("moon", "Moon"),
    ("star", "Star"),
    ("heart", "Heart"),
    ("coffee", "Coffee"),
    ("home", "Home"),
    ("shield", "Security"),
];

#[derive(Clone, Copy, Debug)]
pub struct WorkflowTemplate {
    pub name_key: &'static str,
    pub steps: &'static [StepType],
}

pub const WORKFLOW_TEMPLATES: [WorkflowTemplate; 3] = [
    WorkflowTemplate { name_key: "Work mode", steps: &[StepType::App, StepType::Url, StepType::Project] },
    WorkflowTemplate { name_key: "Open project", steps: &[StepType::Project, StepType::Folder, StepType::Command] },
    WorkflowTemplate { name_key: "Break time", steps: &[StepType::EchoCmd, StepType::Speak] },
];

pub fn step_type_label(kind: &StepType) -> &'static str {
    match kind {
        StepType::App => tr("App"),
        StepType::EchoCmd => tr("Echo command"),
        StepType::Folder => tr("Folder"),
        StepType::Speak => tr("Speak"),
        StepType::SysAction => tr("System action"),
        StepType::Confirm => tr("Confirm"),
        StepType::Url => tr("Website"),
        StepType::Project => tr("Project"),
        StepType::Command => tr("Terminal"),
        StepType::Delay => tr("Delay"),
        StepType::Unknown(_) => tr("Command"),
    }
}

pub fn step_type_option_label(kind: &StepType) -> &'static str {
    match kind {
        StepType::App => tr("🚀 App (from scanner)"),
        StepType::EchoCmd => tr("⚡ Echo command or widget"),
        StepType::Folder => tr("📁 Open folder in Explorer"),
        StepType::Speak => tr("🔊 Voice announcement (TTS)"),
        StepType::SysAction => tr("⚙️ Windows system action"),
        StepType::Confirm => tr("❓ Ask user confirmation"),
        StepType::Url => tr("🌐 Open URL in browser"),
        StepType::Project => tr("💻 Open project in IDE"),
        StepType::Command => tr("⌨️ Console command / script"),
        StepType::Delay => tr("⏳ Delay"),
        StepType::Unknown(_) => tr("Command"),
    }
}

pub fn step_count_label(count: usize) -> String {
    trn(count as u64, "{n} step", "{n} steps")
}

pub fn step_count_label_for_lang(count: usize, lang: Language) -> String {
    if lang != Language::Uk {
        let unit = if count == 1 { "step" } else { "steps" };
        return format!("{count} {unit}");
    }
    let last = count % 10;
    let teen = (11..=14).contains(&(count % 100));
    let unit = if !teen && last == 1 {
        "крок"
    } else if !teen && (2..=4).contains(&last) {
        "кроки"
    } else {
        "кроків"
    };
    format!("{count} {unit}")
}

const PROTECTED_SYS_ACTIONS: &[&str] = &[
    "shutdown",
    "restart",
    "logoff",
    "signout",
    "hibernate",
    "sleep",
    "empty_recycle_bin",
];

static PROTECTED_CMD_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(rm|rmdir|rd|del|erase|format|diskpart|shutdown|reg\s+delete|remove-item|mkfs|dd)\b|/s\s+/q|-rf",
    )
    .ok()
});

/// Conservative preflight matching old `isProtectedWorkflow`.
pub fn is_protected_workflow(wf: &WorkflowAlias) -> bool {
    wf.steps.iter().any(|step| match step.kind {
        StepType::SysAction => {
            let lower = step.target.trim().to_ascii_lowercase();
            PROTECTED_SYS_ACTIONS.contains(&lower.as_str())
        }
        StepType::Command => PROTECTED_CMD_RE.as_ref().is_some_and(|re| re.is_match(&step.target)),
        _ => false,
    })
}

pub fn filter_workflows<'a>(items: &'a [WorkflowAlias], query: &str) -> Vec<(usize, &'a WorkflowAlias)> {
    let needle = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, wf)| {
            if needle.is_empty() {
                return true;
            }
            let hay = format!("{} {} /{}", wf.name, wf.description, wf.alias).to_lowercase();
            hay.contains(&needle)
        })
        .collect()
}

/// Concise step summary used in the list subtitle when description is empty.
pub fn workflow_summary(wf: &WorkflowAlias) -> String {
    let parts: Vec<String> = wf
        .steps
        .iter()
        .take(3)
        .map(|s| {
            if s.target.trim().is_empty() {
                step_type_label(&s.kind).to_string()
            } else {
                s.target.trim().to_string()
            }
        })
        .collect();
    let count = step_count_label(wf.steps.len());
    if parts.is_empty() {
        count
    } else {
        format!("{} · {count}", parts.join(", "))
    }
}

#[derive(Clone, Debug, Default)]
pub struct FormContext {
    pub projects: Vec<ProjectItem>,
    pub ides: Vec<IdeFound>,
    pub apps: Vec<AppItem>,
    pub commands: Vec<SlashCommand>,
}

impl FormContext {
    /// Discovered IDEs merged after the three built-in defaults, deduplicated by slug.
    pub fn ide_options(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> =
            DEFAULT_IDES.iter().map(|(s, n)| ((*s).to_string(), (*n).to_string())).collect();
        for ide in &self.ides {
            if !out.iter().any(|(s, _)| s.eq_ignore_ascii_case(&ide.slug)) {
                out.push((ide.slug.clone(), ide.name.clone()));
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct StepDraft {
    pub kind: StepType,
    pub target: TextBox,
    pub args: TextBox,
    pub working_dir: TextBox,
    pub delay_ms: TextBox,
}

impl StepDraft {
    pub fn new(kind: StepType) -> Self {
        let target = if kind == StepType::SysAction { "lock" } else { "" };
        let args = if kind == StepType::Project { "antigravity" } else { "" };
        Self {
            kind,
            target: TextBox::from_text(target),
            args: TextBox::from_text(args),
            working_dir: TextBox::new(),
            delay_ms: TextBox::from_text("0"),
        }
    }

    pub fn from_step(step: &WorkflowStep) -> Self {
        let target = if step.kind == StepType::SysAction && step.target.trim().is_empty() {
            "lock"
        } else {
            &step.target
        };
        let args = if step.kind == StepType::Project && step.args.trim().is_empty() {
            "antigravity"
        } else {
            &step.args
        };
        Self {
            kind: step.kind.clone(),
            target: TextBox::from_text(target),
            args: TextBox::from_text(args),
            working_dir: TextBox::from_text(&step.working_dir),
            delay_ms: TextBox::from_text(&step.delay_ms.max(0).to_string()),
        }
    }

    pub fn to_step(&self) -> WorkflowStep {
        let delay_ms = self.delay_ms.text().trim().parse::<i64>().unwrap_or(0).max(0);
        let target = if self.kind == StepType::SysAction && self.target.text().trim().is_empty() {
            "lock".to_string()
        } else {
            self.target.text().to_string()
        };
        WorkflowStep {
            kind: self.kind.clone(),
            target,
            args: self.args.text().to_string(),
            working_dir: self.working_dir.text().to_string(),
            delay_ms,
            extra: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FormErrors {
    pub name: Option<String>,
    pub alias: Option<String>,
    pub steps: Option<String>,
}

impl FormErrors {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.alias.is_none() && self.steps.is_none()
    }

    pub fn messages(&self) -> Vec<&str> {
        [self.name.as_deref(), self.alias.as_deref(), self.steps.as_deref()].into_iter().flatten().collect()
    }
}

#[derive(Clone, Debug)]
pub struct AliasForm {
    pub mode: FormMode,
    pub initial: WorkflowAlias,
    pub id: String,
    pub created_at: String,
    pub name: TextBox,
    pub alias: TextBox,
    pub description: TextBox,
    pub icon: String,
    pub color: String,
    pub project_path: String,
    pub steps: Vec<StepDraft>,
    pub expanded_step: Option<usize>,
    pub adding_step: bool,
    pub advanced_open: bool,
    pub errors: FormErrors,
    pub server_error: String,
    pub icon_error: String,
    pub run_result: String,
}

impl AliasForm {
    pub fn new(mode: FormMode) -> Self {
        Self::from_workflow(WorkflowAlias::default(), mode)
    }

    pub fn from_workflow(wf: WorkflowAlias, mode: FormMode) -> Self {
        let steps: Vec<StepDraft> = wf.steps.iter().map(StepDraft::from_step).collect();
        let expanded_step = if mode == FormMode::Alias && steps.len() == 1 && steps[0].target.text().is_empty() {
            Some(0)
        } else {
            None
        };
        Self {
            mode,
            id: wf.id.clone(),
            created_at: wf.created_at.clone(),
            name: TextBox::from_text(&wf.name),
            alias: TextBox::from_text(&wf.alias),
            description: TextBox::from_text(&wf.description),
            icon: wf.icon.clone(),
            color: wf.color.clone(),
            project_path: wf.project_path.clone(),
            steps,
            expanded_step,
            adding_step: false,
            advanced_open: false,
            errors: FormErrors::default(),
            server_error: String::new(),
            icon_error: String::new(),
            run_result: String::new(),
            initial: wf,
        }
    }

    pub fn from_template(name: &str, types: &[StepType], mode: FormMode) -> Self {
        let wf = WorkflowAlias {
            name: name.to_string(),
            steps: types.iter().cloned().map(|kind| WorkflowStep { kind, ..Default::default() }).collect(),
            ..Default::default()
        };
        let mut form = Self::from_workflow(wf, mode);
        if !form.steps.is_empty() {
            form.expanded_step = Some(0);
        }
        form
    }

    pub fn to_workflow(&self) -> WorkflowAlias {
        WorkflowAlias {
            id: self.id.clone(),
            name: self.name.text().trim().to_string(),
            alias: self.alias.text().trim().to_ascii_lowercase(),
            description: self.description.text().trim().to_string(),
            icon: self.icon.clone(),
            color: self.color.clone(),
            project_path: self.project_path.clone(),
            steps: self.steps.iter().map(StepDraft::to_step).collect(),
            created_at: self.created_at.clone(),
            extra: self.initial.extra.clone(),
        }
    }

    pub fn is_dirty(&self) -> bool {
        let cur = self.to_workflow();
        cur.name != self.initial.name.trim()
            || cur.alias != self.initial.alias.trim().to_ascii_lowercase()
            || cur.description != self.initial.description.trim()
            || cur.icon != self.initial.icon
            || cur.project_path != self.initial.project_path
            || cur.steps != self.initial.steps
    }

    pub fn add_step(&mut self, kind: StepType) {
        self.steps.push(StepDraft::new(kind));
        self.expanded_step = Some(self.steps.len() - 1);
        self.adding_step = false;
        self.errors.steps = None;
    }

    pub fn remove_step(&mut self, index: usize) {
        if index >= self.steps.len() {
            return;
        }
        self.steps.remove(index);
        self.expanded_step = match self.expanded_step {
            Some(exp) if exp == index => None,
            Some(exp) if exp > index => Some(exp - 1),
            other => other,
        };
    }

    pub fn move_step(&mut self, index: usize, up: bool) -> bool {
        let target = if up {
            index.checked_sub(1)
        } else if index + 1 < self.steps.len() {
            Some(index + 1)
        } else {
            None
        };
        let Some(to) = target.filter(|&t| index < self.steps.len() && t < self.steps.len()) else {
            return false;
        };
        self.steps.swap(index, to);
        self.expanded_step = match self.expanded_step {
            Some(exp) if exp == index => Some(to),
            Some(exp) if exp == to => Some(index),
            other => other,
        };
        true
    }

    pub fn set_step_kind(&mut self, index: usize, kind: StepType) {
        let Some(step) = self.steps.get_mut(index) else { return };
        *step = StepDraft::new(kind);
    }

    pub fn set_icon(&mut self, icon: &str) -> bool {
        if !valid_workflow_icon(icon) {
            self.icon_error = tr("Invalid alias icon").to_string();
            return false;
        }
        self.icon = icon.to_string();
        self.icon_error.clear();
        true
    }

    pub fn validate(&mut self, existing: &[WorkflowAlias], reserved: &[SlashCommand], lang: Language) -> bool {
        let wf = self.to_workflow();
        let mut errors = FormErrors::default();
        if wf.name.is_empty() {
            errors.name = Some(pick(lang, "Enter workflow name", "Вкажіть назву воркфлоу"));
        }
        if !wf.alias.is_empty() {
            if !is_valid_alias(&wf.alias) {
                errors.alias = Some(pick(lang, "Invalid slash alias", "Некоректний слеш-аліас"));
            } else if workflow_alias_taken(&wf, existing, reserved) {
                errors.alias = Some(pick(lang, "Slash alias is already taken", "Слеш-аліас уже зайнятий"));
            }
        }
        if wf.steps.is_empty() {
            errors.steps = Some(pick(lang, "Add at least one step", "Додайте хоча б один крок"));
        }
        self.errors = errors;
        self.server_error.clear();
        self.errors.is_empty()
    }
}

pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let clean = input.trim();
    if clean.is_empty() || clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some(u32::from(b - b'A')),
            b'a'..=b'z' => Some(u32::from(b - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(b - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    let bytes = clean.as_bytes();
    for (i, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let last = (i + 1) * 4 == bytes.len();
        let pad = if last { chunk.iter().rev().take_while(|&&b| b == b'=').count() } else { 0 };
        if pad > 2 {
            return None;
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let c = if chunk[2] == b'=' && last { 0 } else { val(chunk[2])? };
        let d = if chunk[3] == b'=' && last { 0 } else { val(chunk[3])? };
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xff) as u8);
        }
        if pad == 0 {
            out.push((n & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slash::default_catalog;

    #[test]
    fn protected_workflow_matches_old_safety_rules() {
        let wf = |steps| WorkflowAlias { name: "Test".into(), alias: "t".into(), steps, ..Default::default() };
        for act in ["shutdown", "Restart", "logoff", "signout", "hibernate", "sleep", "empty_recycle_bin"] {
            assert!(
                is_protected_workflow(&wf(vec![WorkflowStep {
                    kind: StepType::SysAction,
                    target: act.into(),
                    ..Default::default()
                }])),
                "{act}"
            );
        }
        assert!(!is_protected_workflow(&wf(vec![WorkflowStep {
            kind: StepType::SysAction,
            target: "lock".into(),
            ..Default::default()
        }])));
        for cmd in ["rm -rf ./dist", "del /s /q C:\\temp", "format D:", "Remove-Item foo", "reg delete HKCU\\x"] {
            assert!(
                is_protected_workflow(&wf(vec![WorkflowStep {
                    kind: StepType::Command,
                    target: cmd.into(),
                    ..Default::default()
                }])),
                "{cmd}"
            );
        }
        for safe in ["docker compose up -d", "git pull", "echo hello"] {
            assert!(
                !is_protected_workflow(&wf(vec![WorkflowStep {
                    kind: StepType::Command,
                    target: safe.into(),
                    ..Default::default()
                }])),
                "{safe}"
            );
        }
    }

    #[test]
    fn validation_checks_name_alias_uniqueness_and_steps() {
        let existing = vec![WorkflowAlias {
            id: "wf_1".into(),
            name: "Existing".into(),
            alias: "work".into(),
            steps: vec![WorkflowStep { kind: StepType::App, target: "code".into(), ..Default::default() }],
            ..Default::default()
        }];
        let reserved = default_catalog();

        let mut form = AliasForm::new(FormMode::Alias);
        assert!(!form.validate(&existing, &reserved, Language::En));
        assert_eq!(form.errors.name.as_deref(), Some("Enter workflow name"));
        assert_eq!(form.errors.alias, None);
        assert_eq!(form.errors.steps.as_deref(), Some("Add at least one step"));

        form.name = TextBox::from_text("My Flow");
        form.alias = TextBox::from_text("bad space!");
        form.add_step(StepType::App);
        assert!(!form.validate(&existing, &reserved, Language::Uk));
        assert_eq!(form.errors.alias.as_deref(), Some("Некоректний слеш-аліас"));

        form.alias = TextBox::from_text("work");
        assert!(!form.validate(&existing, &reserved, Language::En));
        assert_eq!(form.errors.alias.as_deref(), Some("Slash alias is already taken"));

        form.alias = TextBox::from_text("weather");
        assert!(!form.validate(&existing, &reserved, Language::En));
        assert_eq!(form.errors.alias.as_deref(), Some("Slash alias is already taken"));

        form.alias = TextBox::from_text("");
        assert!(form.validate(&existing, &reserved, Language::En));

        // Editing the same workflow allows keeping its own alias.
        let mut edit = AliasForm::from_workflow(existing[0].clone(), FormMode::Workflow);
        assert!(edit.validate(&existing, &reserved, Language::En));
    }

    #[test]
    fn step_list_operations_add_remove_reorder_and_edit() {
        let mut form = AliasForm::new(FormMode::Alias);
        form.add_step(StepType::App);
        form.add_step(StepType::Url);
        form.add_step(StepType::Delay);
        assert_eq!(form.steps.len(), 3);
        assert_eq!(form.expanded_step, Some(2));

        form.steps[0].target = TextBox::from_text("code");
        form.steps[1].target = TextBox::from_text("https://echo.local");
        form.steps[2].delay_ms = TextBox::from_text("500");

        assert!(!form.move_step(0, true));
        assert!(!form.move_step(2, false));
        assert!(form.move_step(2, true));
        assert_eq!(form.expanded_step, Some(1));
        assert_eq!(form.steps[1].kind, StepType::Delay);
        assert_eq!(form.steps[2].kind, StepType::Url);

        form.set_step_kind(2, StepType::SysAction);
        assert_eq!(form.steps[2].kind, StepType::SysAction);
        assert_eq!(form.steps[2].target.text(), "lock");

        form.remove_step(0);
        assert_eq!(form.steps.len(), 2);
        assert_eq!(form.expanded_step, Some(0));
        form.remove_step(0);
        assert_eq!(form.expanded_step, None);
    }

    #[test]
    fn presets_and_icon_validation_match_old_echo() {
        assert_eq!(PRESET_ICONS.len(), 38);
        assert_eq!(SYS_ACTION_PRESETS.len(), 7);
        assert_eq!(COMMAND_PRESETS.len(), 5);
        assert_eq!(STEP_TYPES.len(), 10);

        let mut form = AliasForm::new(FormMode::Workflow);
        assert!(form.set_icon("rocket"));
        assert_eq!(form.icon, "rocket");
        assert!(!form.set_icon("bad icon!!"));
        assert!(!form.icon_error.is_empty());
        assert!(form.set_icon(""));
        assert!(form.icon_error.is_empty());
    }

    #[test]
    fn step_count_uk_and_en_plurals_and_search_filter() {
        assert_eq!(step_count_label_for_lang(0, Language::En), "0 steps");
        assert_eq!(step_count_label_for_lang(1, Language::En), "1 step");
        assert_eq!(step_count_label_for_lang(3, Language::En), "3 steps");
        assert_eq!(step_count_label_for_lang(0, Language::Uk), "0 кроків");
        assert_eq!(step_count_label_for_lang(1, Language::Uk), "1 крок");
        assert_eq!(step_count_label_for_lang(2, Language::Uk), "2 кроки");
        assert_eq!(step_count_label_for_lang(5, Language::Uk), "5 кроків");
        assert_eq!(step_count_label_for_lang(11, Language::Uk), "11 кроків");
        assert_eq!(step_count_label_for_lang(21, Language::Uk), "21 крок");
        assert_eq!(step_count_label_for_lang(24, Language::Uk), "24 кроки");

        let list = vec![
            WorkflowAlias {
                id: "1".into(),
                name: "Morning Work".into(),
                alias: "morning".into(),
                description: "Open IDE and music".into(),
                ..Default::default()
            },
            WorkflowAlias {
                id: "2".into(),
                name: "Clean".into(),
                alias: "clean".into(),
                description: "Temp files".into(),
                ..Default::default()
            },
        ];
        assert_eq!(filter_workflows(&list, "").len(), 2);
        assert_eq!(filter_workflows(&list, "/morn").len(), 1);
        assert_eq!(filter_workflows(&list, "music").len(), 1);
        assert_eq!(filter_workflows(&list, "zzz").len(), 0);
    }

    #[test]
    fn dirty_tracking_and_base64_roundtrip() {
        let wf = WorkflowAlias {
            id: "wf_1".into(),
            name: "Dev".into(),
            alias: "dev".into(),
            steps: vec![WorkflowStep { kind: StepType::App, target: "code".into(), ..Default::default() }],
            ..Default::default()
        };
        let mut form = AliasForm::from_workflow(wf, FormMode::Alias);
        assert!(!form.is_dirty());
        form.description = TextBox::from_text("Open VS Code");
        assert!(form.is_dirty());

        let raw = b"hello world\x00\xff";
        let enc = base64_encode(raw);
        assert_eq!(base64_decode(&enc).as_deref(), Some(&raw[..]));
        assert_eq!(base64_decode("bad!"), None);
    }
}
