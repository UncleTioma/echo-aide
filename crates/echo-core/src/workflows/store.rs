use super::types::{WorkflowAlias, WorkflowError};
use super::validation::{
    derive_workflow_alias, sanitize_alias_base, validate_workflow_alias_for_lang, workflow_alias_taken,
};
use crate::catalog::slugify;
use crate::i18n::{language, Language};
use crate::paths::workflows_path;
use crate::resolve::CatalogFlow;
use crate::slash::{SlashCommand, WorkflowItem};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type ReservedProvider = Box<dyn Fn() -> Vec<SlashCommand> + Send + Sync>;
pub type OnWorkflowsChange = Box<dyn Fn(&[WorkflowAlias]) + Send + Sync>;

pub fn parse_workflows_json(data: &[u8]) -> Result<Vec<WorkflowAlias>, serde_json::Error> {
    Ok(serde_json::from_slice::<Option<Vec<WorkflowAlias>>>(data)?.unwrap_or_default())
}

pub fn to_workflows_json(workflows: &[WorkflowAlias]) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec_pretty(workflows)
}

pub fn format_rfc3339_utc(unix_nanos: u128) -> String {
    let total_secs = (unix_nanos / 1_000_000_000) as i64;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let min = (secs_of_day % 3600) / 60;
    let sec = secs_of_day % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn is_zero_timestamp(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t == "0001-01-01T00:00:00Z"
}

fn last_chars(s: &str, count: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    chars[chars.len().saturating_sub(count)..].iter().collect()
}

#[derive(Default)]
pub struct WorkflowStore {
    storage_file: Option<PathBuf>,
    workflows: Vec<WorkflowAlias>,
    reserved_fn: Option<ReservedProvider>,
    on_change: Option<OnWorkflowsChange>,
    last_id_ns: u128,
}

impl WorkflowStore {
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::open(workflows_path(data_dir))
    }

    pub fn open(storage_file: PathBuf) -> Self {
        let workflows = fs::read(&storage_file)
            .ok()
            .and_then(|data| parse_workflows_json(&data).ok())
            .unwrap_or_default();
        Self {
            storage_file: Some(storage_file),
            workflows,
            reserved_fn: None,
            on_change: None,
            last_id_ns: 0,
        }
    }

    pub fn in_memory() -> Self {
        Self {
            storage_file: None,
            workflows: Vec::new(),
            reserved_fn: None,
            on_change: None,
            last_id_ns: 0,
        }
    }

    pub fn storage_path(&self) -> Option<&Path> {
        self.storage_file.as_deref()
    }

    pub fn set_reserved_provider(&mut self, provider: ReservedProvider) {
        self.reserved_fn = Some(provider);
    }

    pub fn set_on_change(&mut self, cb: OnWorkflowsChange) {
        self.on_change = Some(cb);
    }

    pub fn workflows(&self) -> &[WorkflowAlias] {
        &self.workflows
    }

    pub fn get_workflows(&self) -> Vec<WorkflowAlias> {
        self.workflows.clone()
    }

    pub fn get_workflow(&self, id_or_alias: &str) -> Option<WorkflowAlias> {
        let clean = id_or_alias.trim().to_lowercase();
        if clean.is_empty() {
            return None;
        }
        let clean_slug = slugify(&clean);
        self.workflows
            .iter()
            .find(|wf| {
                wf.id.eq_ignore_ascii_case(&clean)
                    || wf.alias.eq_ignore_ascii_case(&clean)
                    || wf.name.trim().to_lowercase() == clean
                    || (!clean_slug.is_empty() && slugify(&wf.name) == clean_slug)
            })
            .cloned()
    }

    pub fn slash_items(&self) -> Vec<WorkflowItem> {
        self.workflows.iter().map(WorkflowAlias::to_slash_item).collect()
    }

    pub fn catalog_flows(&self) -> Vec<CatalogFlow> {
        self.workflows.iter().map(WorkflowAlias::to_catalog_flow).collect()
    }

    pub fn save_workflow(&mut self, wf: WorkflowAlias) -> Result<(), WorkflowError> {
        self.save_workflow_for_lang(wf, language())
    }

    pub fn save_workflow_for_lang(
        &mut self,
        mut wf: WorkflowAlias,
        lang: Language,
    ) -> Result<(), WorkflowError> {
        let reserved = self.reserved_fn.as_ref().map(|f| f()).unwrap_or_default();
        wf.name = wf.name.trim().to_string();
        let now_ns = self.next_unix_nanos();
        if wf.id.is_empty() {
            wf.id = format!("wf_{now_ns}");
            if is_zero_timestamp(&wf.created_at) {
                wf.created_at = format_rfc3339_utc(now_ns);
            }
        }
        if wf.alias.trim().is_empty() {
            let mut base = sanitize_alias_base(&wf.name);
            if base.is_empty() {
                base = format!("wf-{}", last_chars(&wf.id, 6));
            }
            let existing = &self.workflows;
            let wf_id = wf.id.clone();
            wf.alias = derive_workflow_alias(&base, |alias| {
                let candidate = WorkflowAlias {
                    id: wf_id.clone(),
                    alias: alias.to_string(),
                    ..WorkflowAlias::default()
                };
                workflow_alias_taken(&candidate, existing, &reserved)
            });
        } else {
            wf.alias = slugify(&wf.alias);
        }

        validate_workflow_alias_for_lang(&wf, &self.workflows, &reserved, lang)
            .map_err(WorkflowError::Validation)?;

        if let Some(existing) = self.workflows.iter_mut().find(|item| item.id == wf.id) {
            if is_zero_timestamp(&wf.created_at) {
                wf.created_at = existing.created_at.clone();
            }
            *existing = wf;
        } else {
            if is_zero_timestamp(&wf.created_at) {
                wf.created_at = format_rfc3339_utc(now_ns);
            }
            self.workflows.push(wf);
        }

        self.save_to_disk()?;
        if let Some(cb) = &self.on_change {
            cb(&self.workflows);
        }
        Ok(())
    }

    pub fn delete_workflow(&mut self, id: &str) -> Result<(), WorkflowError> {
        let clean_id = id.trim();
        if clean_id.is_empty() {
            return Err(WorkflowError::EmptyId);
        }
        let before = self.workflows.len();
        self.workflows.retain(|item| !item.id.eq_ignore_ascii_case(clean_id));
        if self.workflows.len() == before {
            return Err(WorkflowError::NotFound(clean_id.to_string()));
        }
        self.save_to_disk()?;
        if let Some(cb) = &self.on_change {
            cb(&self.workflows);
        }
        Ok(())
    }

    fn next_unix_nanos(&mut self) -> u128 {
        let raw = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let next = if raw <= self.last_id_ns { self.last_id_ns + 1 } else { raw };
        self.last_id_ns = next;
        next
    }

    fn save_to_disk(&self) -> Result<(), WorkflowError> {
        let Some(path) = &self.storage_file else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| WorkflowError::Io(e.to_string()))?;
            }
        }
        let data = to_workflows_json(&self.workflows).map_err(|e| WorkflowError::Io(e.to_string()))?;
        let mut tmp_os = path.as_os_str().to_os_string();
        tmp_os.push(".tmp");
        let tmp_path = PathBuf::from(tmp_os);
        fs::write(&tmp_path, &data).map_err(|e| WorkflowError::Io(e.to_string()))?;
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(WorkflowError::Io(err.to_string()));
        }
        Ok(())
    }
}
