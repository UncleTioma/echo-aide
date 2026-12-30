use super::types::{ActionResult, ExecStatus, StepType, WorkflowAlias, WorkflowRunResult};
use crate::i18n::{language, Language};

fn has_terminal_or_echo_step(wf: &WorkflowAlias) -> bool {
    wf.steps.iter().any(|st| matches!(st.kind, StepType::Command | StepType::EchoCmd))
}

fn workflow_interrupted(res: &WorkflowRunResult) -> bool {
    res.steps.iter().any(|st| matches!(st.status, Some(ExecStatus::Stopped | ExecStatus::Timeout)))
}

pub fn workflow_action_result(
    action_id: &str,
    wf: &WorkflowAlias,
    res: &WorkflowRunResult,
) -> ActionResult {
    workflow_action_result_for_lang(action_id, wf, res, language())
}

pub fn workflow_action_result_for_lang(
    action_id: &str,
    wf: &WorkflowAlias,
    res: &WorkflowRunResult,
    lang: Language,
) -> ActionResult {
    let skipped_suffix = if lang == Language::Uk {
        ". Наступні кроки пропущено."
    } else {
        ". Subsequent steps skipped."
    };

    if let Some(final_res) = &res.final_result {
        let mut out = final_res.clone();
        out.action_id = action_id.to_string();
        out.command_name = wf.alias.clone();
        out.is_app_launch = false;
        if out.kind == "error" && out.message.is_empty() {
            out.message = res.message.clone();
        }
        if workflow_interrupted(res) && !res.message.is_empty() {
            let note = format!("{}{}", res.message, skipped_suffix);
            out.workflow_note = note.clone();
            if out.message.is_empty() {
                out.message = note;
            } else {
                out.message.push_str("\n\n");
                out.message.push_str(&note);
            }
        }
        return out;
    }

    let workflow_note = if workflow_interrupted(res) && !res.message.is_empty() {
        format!("{}{}", res.message, skipped_suffix)
    } else {
        String::new()
    };

    ActionResult {
        action_id: action_id.to_string(),
        command_name: wf.alias.clone(),
        kind: "widget".into(),
        widget_type: "workflow_run".into(),
        widget_data: serde_json::to_value(res).ok(),
        terminal_result: None,
        message: res.message.clone(),
        is_app_launch: res.success && !has_terminal_or_echo_step(wf),
        workflow_note,
    }
}
