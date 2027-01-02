//! Safe command layer: whitelist, parameter validation, confirmation policy, slash parsing and
//! catalog, timers. Pure logic; processes are started by `echo-platform::exec`.

pub mod config;
pub mod confirm;
pub mod params;
pub mod plan;
pub mod slash;
pub mod timer_parse;
pub mod timers;
pub mod user;

pub use config::{
    args_from_json, needs_confirmation, Action, ActionOrigin, Args, CommandDef, CommandsConfig, Validated,
};
pub use plan::ExecPlan;

use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandError {
    NoCommands,
    NotWhitelisted(String),
    MissingParam { command: String, param: String },
    EmptyParam(String),
    InvalidParam { command: String, param: String, reason: &'static str },
    UndefinedParam { command: String, param: String },
    InvalidTemplate { command: String, reason: String },
    Parse(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandError::NoCommands => f.write_str("no commands configured"),
            CommandError::NotWhitelisted(n) => write!(f, "command {n:?} is not in whitelist"),
            CommandError::MissingParam { command, param } => {
                write!(f, "missing required parameter {param:?} for command {command:?}")
            }
            CommandError::EmptyParam(p) => write!(f, "parameter {p:?} cannot be empty"),
            CommandError::InvalidParam { command, param, reason } => {
                write!(f, "parameter {param:?} of command {command:?} is rejected: {reason}")
            }
            CommandError::UndefinedParam { command, param } => {
                write!(f, "command {command:?} references undefined parameter {param:?}")
            }
            CommandError::InvalidTemplate { command, reason } => {
                write!(f, "command {command:?} has an unsafe template: {reason}")
            }
            CommandError::Parse(e) => write!(f, "cannot read commands: {e}"),
        }
    }
}

impl std::error::Error for CommandError {}
