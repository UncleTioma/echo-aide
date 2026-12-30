use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

pub const COMMAND_TIMEOUT_MS: u64 = 5 * 60 * 1000;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum StepType {
    App,
    EchoCmd,
    Folder,
    Speak,
    SysAction,
    Confirm,
    Url,
    Project,
    Command,
    Delay,
    Unknown(String),
}

impl Default for StepType {
    fn default() -> Self {
        Self::Unknown(String::new())
    }
}

impl StepType {
    pub fn as_str(&self) -> &str {
        match self {
            Self::App => "app",
            Self::EchoCmd => "echo_cmd",
            Self::Folder => "folder",
            Self::Speak => "speak",
            Self::SysAction => "sys_action",
            Self::Confirm => "confirm",
            Self::Url => "url",
            Self::Project => "project",
            Self::Command => "command",
            Self::Delay => "delay",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "app" => Self::App,
            "echo_cmd" => Self::EchoCmd,
            "folder" => Self::Folder,
            "speak" => Self::Speak,
            "sys_action" => Self::SysAction,
            "confirm" => Self::Confirm,
            "url" => Self::Url,
            "project" => Self::Project,
            "command" => Self::Command,
            "delay" => Self::Delay,
            other => Self::Unknown(other.to_string()),
        }
    }
}

impl fmt::Display for StepType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for StepType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for StepType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::parse(&s))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecStatus {
    #[default]
    Done,
    Stopped,
    Timeout,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowStep {
    #[serde(rename = "type")]
    pub kind: StepType,
    pub target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub args: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub working_dir: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub delay_ms: i64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowAlias {
    pub id: String,
    pub name: String,
    pub alias: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project_path: String,
    #[serde(deserialize_with = "null_as_empty_vec")]
    pub steps: Vec<WorkflowStep>,
    pub created_at: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl WorkflowAlias {
    pub fn to_slash_item(&self) -> crate::slash::WorkflowItem {
        crate::slash::WorkflowItem { alias: self.alias.clone(), name: self.name.clone() }
    }

    pub fn to_catalog_flow(&self) -> crate::resolve::CatalogFlow {
        crate::resolve::CatalogFlow { alias: self.alias.clone(), name: self.name.clone() }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowStepResult {
    pub step_idx: usize,
    #[serde(rename = "type")]
    pub kind: StepType,
    pub target: String,
    pub success: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<ExecStatus>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalExecResult {
    pub exec_id: String,
    pub exit_code: i32,
    pub duration_ms: i64,
    pub success: bool,
    pub status: ExecStatus,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub output: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionResult {
    pub action_id: String,
    pub command_name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub widget_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_result: Option<TerminalExecResult>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(skip_serializing_if = "is_false")]
    pub is_app_launch: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workflow_note: String,
}

impl ActionResult {
    pub fn error(command_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            command_name: command_name.into(),
            kind: "error".into(),
            message: message.into(),
            ..Self::default()
        }
    }

    pub fn text(command_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            command_name: command_name.into(),
            kind: "text".into(),
            message: message.into(),
            ..Self::default()
        }
    }

    pub fn widget(
        command_name: impl Into<String>,
        widget_type: impl Into<String>,
        widget_data: serde_json::Value,
        message: impl Into<String>,
    ) -> Self {
        Self {
            command_name: command_name.into(),
            kind: "widget".into(),
            widget_type: widget_type.into(),
            widget_data: Some(widget_data),
            message: message.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowRunResult {
    pub workflow_id: String,
    pub alias: String,
    pub success: bool,
    pub duration_ms: i64,
    pub steps: Vec<WorkflowStepResult>,
    pub message: String,
    #[serde(skip)]
    pub final_result: Option<ActionResult>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkflowError {
    NotFound(String),
    EmptyId,
    Validation(String),
    Cancelled,
    Io(String),
}

impl fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "workflow \"{id}\" not found"),
            Self::EmptyId => f.write_str("empty workflow id"),
            Self::Validation(msg) | Self::Io(msg) => f.write_str(msg),
            Self::Cancelled => f.write_str("workflow cancelled"),
        }
    }
}

impl std::error::Error for WorkflowError {}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn null_as_empty_vec<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}
