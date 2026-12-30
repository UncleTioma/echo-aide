use super::types::{StepType, WorkflowStep};
use crate::i18n::{tr, Language};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkflowProgress {
    pub step: usize,
    pub total: usize,
    pub step_label: String,
    pub kind: StepType,
    pub text: String,
}

pub fn step_label_for_lang(step: &WorkflowStep, lang: Language) -> String {
    let target = step.target.trim();
    if !target.is_empty() {
        return target.to_string();
    }
    match step.kind {
        StepType::App => {
            if lang == Language::Uk {
                "Додаток"
            } else {
                "App"
            }
        }
        StepType::EchoCmd => {
            if lang == Language::Uk {
                "Команда Ехо"
            } else {
                "Echo command"
            }
        }
        StepType::Folder => {
            if lang == Language::Uk {
                "Папка"
            } else {
                "Folder"
            }
        }
        StepType::Speak => {
            if lang == Language::Uk {
                "Озвучити"
            } else {
                "Speak"
            }
        }
        StepType::SysAction => {
            if lang == Language::Uk {
                "Системна дія"
            } else {
                "System action"
            }
        }
        StepType::Confirm => {
            if lang == Language::Uk {
                "Підтвердження"
            } else {
                "Confirm"
            }
        }
        StepType::Url => {
            if lang == Language::Uk {
                "Сайт"
            } else {
                "Website"
            }
        }
        StepType::Project => {
            if lang == Language::Uk {
                "Проєкт"
            } else {
                "Project"
            }
        }
        StepType::Command => {
            if lang == Language::Uk {
                "Термінал"
            } else {
                "Terminal"
            }
        }
        StepType::Delay => {
            if lang == Language::Uk {
                "Затримка"
            } else {
                "Delay"
            }
        }
        StepType::Unknown(_) => {
            if lang == Language::Uk {
                "Крок"
            } else {
                "Step"
            }
        }
    }
    .to_string()
}

pub fn format_progress(step: usize, total: usize, label: &str, lang: Language) -> String {
    let prefix =
        if lang == Language::Uk { format!("Крок {step} з {total}") } else { format!("Step {step} of {total}") };
    let clean = label.trim();
    if clean.is_empty() {
        prefix
    } else {
        format!("{prefix}: {clean}")
    }
}

pub fn build_progress(step_idx: usize, total: usize, step: &WorkflowStep, lang: Language) -> WorkflowProgress {
    let n = step_idx + 1;
    let label = step_label_for_lang(step, lang);
    let text = format_progress(n, total, &label, lang);
    WorkflowProgress { step: n, total, step_label: label, kind: step.kind.clone(), text }
}

pub fn format_final_message(wf_name: &str, total: usize, success: bool, interrupt_msg: &str, lang: Language) -> String {
    if !interrupt_msg.is_empty() {
        return interrupt_msg.to_string();
    }
    if !success {
        return if lang == Language::Uk {
            format!("Воркфлоу {wf_name:?} завершено з помилками")
        } else {
            format!("Workflow {wf_name:?} completed with errors")
        };
    }
    if lang == Language::Uk {
        format!("Воркфлоу {wf_name:?} успішно виконано ({total} кроків)")
    } else {
        format!("Workflow {wf_name:?} completed successfully ({total} steps)")
    }
}

pub fn skipped_speak_note(reason: &str, lang: Language) -> String {
    let clean = reason.trim();
    if clean.is_empty() {
        return if lang == Language::Uk { "Пропущено".to_string() } else { "Skipped".to_string() };
    }
    if lang == Language::Uk {
        format!("Пропущено: {clean}")
    } else {
        format!("Skipped: {clean}")
    }
}

pub fn confirm_labels(is_command: bool) -> (&'static str, &'static str, &'static str) {
    if is_command {
        (tr("Confirmation required"), tr("Run (Enter)"), tr("Cancel (Esc)"))
    } else {
        (tr("Confirmation required"), tr("Continue"), tr("Cancel"))
    }
}

pub fn confirm_labels_for_lang(is_command: bool, lang: Language) -> (&'static str, &'static str, &'static str) {
    match (is_command, lang) {
        (true, Language::Uk) => ("Потрібне підтвердження дії", "Виконати (Enter)", "Скасувати (Esc)"),
        (true, Language::En) => ("Confirmation required", "Run (Enter)", "Cancel (Esc)"),
        (false, Language::Uk) => ("Потрібне підтвердження дії", "Продовжити", "Скасувати"),
        (false, Language::En) => ("Confirmation required", "Continue", "Cancel"),
    }
}
