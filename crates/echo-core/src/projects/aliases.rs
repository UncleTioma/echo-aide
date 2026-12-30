use crate::catalog::slugify;
use crate::commands::CommandsConfig;
use crate::i18n::tr;
use crate::resolve::registry;
use crate::slash::{default_catalog, AppItem, WorkflowItem};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const ALIASES_FILE: &str = "aliases.json";
pub const BROKEN_ALIASES_FILE: &str = "aliases.broken.json";
pub const GO_WORKFLOWS_FILE: &str = "workflows.json";

const MAX_ICON_DATA_URL_LEN: usize = 32 * 1024;

pub fn aliases_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ALIASES_FILE)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AliasKind {
    #[default]
    App,
    Folder,
    Url,
    Command,
}

impl AliasKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Folder => "folder",
            Self::Url => "url",
            Self::Command => "command",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "app" => Some(Self::App),
            "folder" | "dir" | "directory" => Some(Self::Folder),
            "url" | "web" | "site" => Some(Self::Url),
            "command" | "cmd" | "shell" => Some(Self::Command),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserAlias {
    pub id: String,
    pub name: String,
    pub alias: String,
    #[serde(rename = "type")]
    pub kind: AliasKind,
    pub target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub args: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub working_dir: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub created_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AliasActionPlan {
    LaunchApp {
        target: String,
        resolved_slug: String,
        args: String,
    },
    OpenFolder {
        path: String,
    },
    OpenUrl {
        url: String,
    },
    RunCommand {
        command: String,
        args: String,
        working_dir: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AliasError {
    EmptyName,
    InvalidAlias,
    EmptyTarget,
    InvalidIcon,
    AliasTaken(String),
    NotFound(String),
    EmptyId,
    Io(String),
}

impl fmt::Display for AliasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str(tr("Enter alias name")),
            Self::InvalidAlias => f.write_str(tr("Invalid slash alias")),
            Self::EmptyTarget => f.write_str(tr("Enter alias target")),
            Self::InvalidIcon => f.write_str(tr("Invalid alias icon")),
            Self::AliasTaken(_) => f.write_str(tr("Slash alias is already taken")),
            Self::NotFound(_) => f.write_str(tr("Alias not found")),
            Self::EmptyId => f.write_str("empty alias id"),
            Self::Io(e) => write!(f, "aliases storage error: {e}"),
        }
    }
}

impl std::error::Error for AliasError {}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ImportReport {
    pub imported: Vec<UserAlias>,
    pub skipped_multi_step: usize,
    pub skipped_unsupported: usize,
    pub skipped_invalid: usize,
}

pub fn is_valid_alias_slug(alias: &str) -> bool {
    !alias.is_empty() && alias.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

pub fn sanitize_alias_slug(raw: &str) -> String {
    let s = slugify(raw);
    let mut out = String::with_capacity(s.len());
    let mut prev_dash = false;
    for b in s.bytes() {
        if b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' {
            out.push(b as char);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn valid_alias_icon(icon: &str) -> bool {
    if icon.is_empty() {
        return true;
    }
    if icon.len() <= 64 && icon.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'-')) {
        return true;
    }
    if icon.len() > MAX_ICON_DATA_URL_LEN {
        return false;
    }
    let rest = icon
        .strip_prefix("data:image/png;base64,")
        .or_else(|| icon.strip_prefix("data:image/jpeg;base64,"))
        .or_else(|| icon.strip_prefix("data:image/webp;base64,"));
    let Some(b64) = rest else {
        return false;
    };
    let trimmed = b64.trim_end_matches('=');
    let pad = b64.len() - trimmed.len();
    !b64.is_empty()
        && pad <= 2
        && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

pub fn normalize_alias_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.contains("://") || lower.starts_with("mailto:") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

pub fn resolve_registry_app_alias(query: &str) -> Option<&'static str> {
    let clean = query.trim().to_lowercase();
    if clean.is_empty() {
        return None;
    }
    let slug = slugify(&clean);
    registry()
        .app_aliases
        .iter()
        .find(|(k, _)| {
            let kl = k.trim().to_lowercase();
            kl == clean || (!slug.is_empty() && kl == slug)
        })
        .map(|(_, v)| v.trim())
}

fn is_reserved_command(alias: &str, cfg: Option<&CommandsConfig>) -> bool {
    for cmd in default_catalog() {
        let word = cmd.name.trim_start_matches('/').split_whitespace().next().unwrap_or("");
        if !word.is_empty() && word.eq_ignore_ascii_case(alias) {
            return true;
        }
    }
    if let Some(cfg) = cfg {
        if cfg.commands.keys().any(|name| name.eq_ignore_ascii_case(alias)) {
            return true;
        }
    }
    false
}

pub fn validate_alias(
    item: &UserAlias,
    existing: &[UserAlias],
    cfg: Option<&CommandsConfig>,
) -> Result<(), AliasError> {
    if item.name.trim().is_empty() {
        return Err(AliasError::EmptyName);
    }
    if !is_valid_alias_slug(&item.alias) {
        return Err(AliasError::InvalidAlias);
    }
    if item.target.trim().is_empty() {
        return Err(AliasError::EmptyTarget);
    }
    if !valid_alias_icon(&item.icon) {
        return Err(AliasError::InvalidIcon);
    }
    if existing.iter().any(|other| other.id != item.id && other.alias.eq_ignore_ascii_case(&item.alias))
        || is_reserved_command(&item.alias, cfg)
    {
        return Err(AliasError::AliasTaken(item.alias.clone()));
    }
    Ok(())
}

pub fn derive_alias(name: &str, existing: &[UserAlias], self_id: &str, cfg: Option<&CommandsConfig>) -> String {
    let mut base = sanitize_alias_slug(name);
    if base.is_empty() {
        base = "alias".to_string();
    }
    let taken = |candidate: &str| {
        existing
            .iter()
            .any(|other| other.id != self_id && other.alias.eq_ignore_ascii_case(candidate))
            || is_reserved_command(candidate, cfg)
    };
    if !taken(&base) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GoWorkflowStep {
    #[serde(rename = "type")]
    kind: String,
    target: String,
    args: String,
    working_dir: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawAliasObject {
    id: String,
    name: String,
    alias: String,
    #[serde(rename = "type")]
    kind: String,
    target: String,
    args: String,
    working_dir: String,
    description: String,
    icon: String,
    color: String,
    created_at: String,
    steps: Vec<GoWorkflowStep>,
}

pub fn import_go_workflows_json(json: &str) -> Result<ImportReport, serde_json::Error> {
    let entries: Vec<RawAliasObject> = serde_json::from_str(json)?;
    let mut report = ImportReport::default();
    let mut seen_aliases = Vec::<String>::new();

    for raw in entries {
        let (kind_raw, target, args, working_dir, is_go_wf) = if !raw.steps.is_empty() {
            if raw.steps.len() != 1 {
                report.skipped_multi_step += 1;
                continue;
            }
            let step = &raw.steps[0];
            (
                step.kind.as_str(),
                step.target.trim(),
                step.args.trim(),
                step.working_dir.trim(),
                true,
            )
        } else {
            (
                raw.kind.as_str(),
                raw.target.trim(),
                raw.args.trim(),
                raw.working_dir.trim(),
                false,
            )
        };

        let kind = if kind_raw.trim().is_empty() && !is_go_wf {
            AliasKind::App
        } else if let Some(k) = AliasKind::parse(kind_raw) {
            k
        } else {
            report.skipped_unsupported += 1;
            continue;
        };

        if raw.name.trim().is_empty() || target.is_empty() {
            report.skipped_invalid += 1;
            continue;
        }
        let alias = if raw.alias.trim().is_empty() {
            sanitize_alias_slug(&raw.name)
        } else {
            sanitize_alias_slug(&raw.alias)
        };
        if !is_valid_alias_slug(&alias)
            || seen_aliases.iter().any(|a| a.eq_ignore_ascii_case(&alias))
        {
            report.skipped_invalid += 1;
            continue;
        }
        let id = if raw.id.trim().is_empty() {
            format!("alias_{alias}")
        } else {
            raw.id
        };
        seen_aliases.push(alias.clone());
        report.imported.push(UserAlias {
            id,
            name: raw.name.trim().to_string(),
            alias,
            kind,
            target: target.to_string(),
            args: args.to_string(),
            working_dir: working_dir.to_string(),
            description: raw.description.trim().to_string(),
            icon: raw.icon,
            color: raw.color,
            created_at: raw.created_at,
        });
    }

    Ok(report)
}

pub fn import_aliases_from_dir(old_data_dir: &Path) -> Result<ImportReport, AliasError> {
    let aliases_file = old_data_dir.join(ALIASES_FILE);
    let path = if aliases_file.is_file() {
        aliases_file
    } else {
        old_data_dir.join(GO_WORKFLOWS_FILE)
    };
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ImportReport::default()),
        Err(e) => return Err(AliasError::Io(e.to_string())),
    };
    import_go_workflows_json(&text).map_err(|e| AliasError::Io(e.to_string()))
}

#[derive(Clone, Debug, Default)]
pub struct AliasStore {
    storage_file: Option<PathBuf>,
    aliases: Vec<UserAlias>,
    next_id: u64,
    had_broken_file: bool,
}

impl AliasStore {
    pub fn new(storage_file: Option<PathBuf>) -> Self {
        let mut store = Self {
            storage_file,
            aliases: Vec::new(),
            next_id: 1,
            had_broken_file: false,
        };
        store.load();
        store
    }

    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::new(Some(aliases_path(data_dir)))
    }

    pub fn from_env() -> Self {
        let path = crate::paths::data_dir_from_env().map(|d| aliases_path(&d));
        Self::new(path)
    }

    pub fn had_broken_file(&self) -> bool {
        self.had_broken_file
    }

    pub fn load(&mut self) {
        let Some(path) = &self.storage_file else {
            return;
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        if let Ok(values) = serde_json::from_str::<Vec<serde_json::Value>>(&raw) {
            let has_steps = values.iter().any(|v| v.get("steps").is_some());
            if has_steps {
                if let Ok(report) = import_go_workflows_json(&raw) {
                    self.aliases = report.imported;
                    self.sync_next_id();
                    return;
                }
            } else if let Ok(list) = serde_json::from_str::<Vec<UserAlias>>(&raw) {
                self.aliases = list;
                self.sync_next_id();
                return;
            }
        }
        self.had_broken_file = true;
        if let Some(parent) = path.parent() {
            let broken = parent.join(BROKEN_ALIASES_FILE);
            let _ = fs::copy(path, broken);
        }
        self.aliases.clear();
    }

    fn sync_next_id(&mut self) {
        let max_num = self
            .aliases
            .iter()
            .filter_map(|a| a.id.strip_prefix("alias_")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(max_num + 1);
    }

    fn save(&self) -> Result<(), AliasError> {
        let Some(path) = &self.storage_file else {
            return Ok(());
        };
        let json = serde_json::to_string_pretty(&self.aliases)
            .map_err(|e| AliasError::Io(e.to_string()))?;
        write_atomic(path, json.as_bytes()).map_err(|e| AliasError::Io(e.to_string()))
    }

    pub fn list(&self) -> &[UserAlias] {
        &self.aliases
    }

    pub fn get(&self, id_or_alias: &str) -> Option<&UserAlias> {
        let clean = id_or_alias.trim();
        if clean.is_empty() {
            return None;
        }
        let slug = slugify(clean);
        self.aliases.iter().find(|item| {
            item.id.eq_ignore_ascii_case(clean)
                || item.alias.eq_ignore_ascii_case(clean)
                || (!slug.is_empty() && slugify(&item.name) == slug)
        })
    }

    pub fn save_alias(
        &mut self,
        mut item: UserAlias,
        now_rfc3339: &str,
        cfg: Option<&CommandsConfig>,
    ) -> Result<UserAlias, AliasError> {
        item.name = item.name.trim().to_string();
        item.target = item.target.trim().to_string();
        item.args = item.args.trim().to_string();
        item.working_dir = item.working_dir.trim().to_string();
        item.description = item.description.trim().to_string();

        if item.id.trim().is_empty() {
            item.id = format!("alias_{}", self.next_id);
            self.next_id += 1;
            if item.created_at.is_empty() && !now_rfc3339.is_empty() {
                item.created_at = now_rfc3339.to_string();
            }
        }
        if item.alias.trim().is_empty() {
            item.alias = derive_alias(&item.name, &self.aliases, &item.id, cfg);
        } else {
            item.alias = sanitize_alias_slug(&item.alias);
        }

        validate_alias(&item, &self.aliases, cfg)?;

        if let Some(existing) = self.aliases.iter_mut().find(|a| a.id == item.id) {
            if item.created_at.is_empty() {
                item.created_at = existing.created_at.clone();
            }
            *existing = item.clone();
        } else {
            if item.created_at.is_empty() && !now_rfc3339.is_empty() {
                item.created_at = now_rfc3339.to_string();
            }
            self.aliases.push(item.clone());
        }
        self.sync_next_id();
        self.save()?;
        Ok(item)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), AliasError> {
        let clean = id.trim();
        if clean.is_empty() {
            return Err(AliasError::EmptyId);
        }
        let before = self.aliases.len();
        self.aliases.retain(|a| !a.id.eq_ignore_ascii_case(clean));
        if self.aliases.len() == before {
            return Err(AliasError::NotFound(clean.to_string()));
        }
        self.save()
    }

    pub fn plan_action(&self, id_or_alias: &str, apps: &[AppItem]) -> Option<AliasActionPlan> {
        let item = self.get(id_or_alias)?;
        Some(plan_alias_action(item, apps))
    }

    pub fn to_workflow_items(&self) -> Vec<WorkflowItem> {
        self.aliases
            .iter()
            .map(|a| WorkflowItem { alias: a.alias.clone(), name: a.name.clone() })
            .collect()
    }

    pub fn to_extra_app_aliases(&self) -> Vec<(String, String)> {
        self.aliases
            .iter()
            .filter(|a| a.kind == AliasKind::App)
            .map(|a| (a.alias.clone(), a.target.clone()))
            .collect()
    }

    pub fn aliases_by_slug(&self, apps: &[AppItem]) -> BTreeMap<String, Vec<String>> {
        let extra = self.to_extra_app_aliases();
        crate::slash::aliases_by_slug(apps, &extra)
    }
}

pub fn plan_alias_action(item: &UserAlias, apps: &[AppItem]) -> AliasActionPlan {
    match item.kind {
        AliasKind::App => {
            let resolved_slug = crate::slash::resolve_app(apps, &item.target)
                .map(|app| app.slug.clone())
                .or_else(|| resolve_registry_app_alias(&item.target).map(str::to_string))
                .unwrap_or_else(|| slugify(&item.target));
            AliasActionPlan::LaunchApp {
                target: item.target.clone(),
                resolved_slug,
                args: item.args.clone(),
            }
        }
        AliasKind::Folder => AliasActionPlan::OpenFolder { path: item.target.clone() },
        AliasKind::Url => AliasActionPlan::OpenUrl { url: normalize_alias_url(&item.target) },
        AliasKind::Command => AliasActionPlan::RunCommand {
            command: item.target.clone(),
            args: item.args.clone(),
            working_dir: (!item.working_dir.is_empty()).then(|| item.working_dir.clone()),
        },
    }
}

pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}
