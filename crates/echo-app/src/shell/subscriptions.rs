//! ChatGPT sign-in and the Claude Code check, shared by the settings and the wizard.
//! Everything slow runs on a worker and wakes the UI loop when done.

use std::path::Path;
use std::sync::{
    mpsc::{channel, Receiver},
    Arc,
};

use echo_brain::{
    http::CancelToken,
    providers::{
        chatgpt::{ChatGptAuth, ChatGptStatus},
        claude_code::{ClaudeCliState, ClaudeCodeProvider},
    },
};
use echo_core::{i18n::tr, settings::Settings};
use echo_platform::uiloop::{post, Event};

use super::chat::provider::{chatgpt_auth, memory_auth, offline};
use super::settings_look::Tone;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ClaudeCliUi {
    #[default]
    NotChecked,
    Checking,
    CliMissing,
    NotSignedIn,
    Ready,
}

impl From<ClaudeCliState> for ClaudeCliUi {
    fn from(state: ClaudeCliState) -> Self {
        match state {
            ClaudeCliState::CliMissing => Self::CliMissing,
            ClaudeCliState::NotSignedIn(_) => Self::NotSignedIn,
            ClaudeCliState::Ready => Self::Ready,
        }
    }
}

/// The real sign-in for a page with data behind it; an empty one for renders.
pub(super) fn auth_for(dir: Option<&Path>) -> Arc<ChatGptAuth> {
    if dir.is_some() {
        chatgpt_auth()
    } else {
        memory_auth()
    }
}

pub(super) fn plan_ready(status: &ChatGptStatus) -> bool {
    status.signed_in && status.plan_enabled
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            work();
            post(Event::WorkerReady);
        })
        .is_ok()
}

/// Opens the browser. `false` if nothing was started (also in tests).
pub(super) fn sign_in(auth: &Arc<ChatGptAuth>) -> bool {
    if offline() {
        return false;
    }
    let auth = auth.clone();
    auth.set_on_change(Some(Arc::new(|_| {
        post(Event::WorkerReady);
    })));
    spawn("echo-chatgpt-signin", move || {
        // The outcome reaches the page through `status()`.
        let _ = auth.sign_in_with(|url| {
            if echo_platform::system_widgets::launch(url) {
                Ok(())
            } else {
                Err(tr("Could not open the browser").into())
            }
        });
    })
}

pub(super) fn sign_out(auth: &Arc<ChatGptAuth>) {
    let auth = auth.clone();
    spawn("echo-chatgpt-signout", move || {
        if let Err(e) = auth.sign_out() {
            echo_platform::warn!("ChatGPT sign-out: {e}");
        }
    });
}

/// Asks the CLI whether it is signed in; no prompt is sent. `None` in tests.
pub(super) fn check_claude() -> Option<Receiver<ClaudeCliUi>> {
    if offline() {
        return None;
    }
    let (tx, rx) = channel();
    spawn("echo-claude-check", move || {
        let state = ClaudeCodeProvider::new().probe_state(&CancelToken::new());
        let _ = tx.send(ClaudeCliUi::from(state));
    })
    .then_some(rx)
}

/// Status chip of the ChatGPT card: tone, text, whether it works.
pub(super) fn chatgpt_chip(status: &ChatGptStatus) -> (Tone, &'static str, bool) {
    if status.signing_in {
        (Tone::Neutral, tr("Signing in…"), false)
    } else if status.needs_reauth {
        (Tone::Warn, tr("Re-login required"), false)
    } else if !status.signed_in {
        (Tone::Bad, tr("Not signed in"), false)
    } else if !status.plan_enabled {
        (Tone::Warn, tr("Plan disabled"), false)
    } else {
        (Tone::Ok, tr("Subscription connected"), true)
    }
}

pub(super) fn claude_chip(state: &ClaudeCliUi) -> (Tone, &'static str, bool) {
    match state {
        ClaudeCliUi::NotChecked => (Tone::Neutral, tr("Not checked"), false),
        ClaudeCliUi::Checking => (Tone::Neutral, tr("Checking…"), false),
        ClaudeCliUi::CliMissing => (Tone::Bad, tr("CLI missing"), false),
        ClaudeCliUi::NotSignedIn => (Tone::Warn, tr("Not signed in"), false),
        ClaudeCliUi::Ready => (Tone::Ok, tr("Ready"), true),
    }
}

pub(super) fn claude_hint(state: &ClaudeCliUi) -> &'static str {
    match state {
        ClaudeCliUi::NotChecked | ClaudeCliUi::Checking => {
            tr("Checks local Claude CLI login without sending a prompt.")
        }
        ClaudeCliUi::CliMissing => tr("Claude CLI (claude) was not found in PATH. Install Claude Code CLI first."),
        ClaudeCliUi::NotSignedIn => tr("Sign in to Claude Code in terminal (claude), then check again."),
        ClaudeCliUi::Ready => tr("Ready to chat using your local Claude Code CLI login."),
    }
}

/// Said wherever Claude Code is picked for the chat.
pub(super) fn claude_note() -> &'static str {
    tr("Runs your own Claude Code with your subscription. Anthropic's rules on this are not clear-cut; an API key is the safe way.")
}

/// The one explanation after a sign-in has turned plan use on.
pub(super) fn plan_news(status: &ChatGptStatus, settings: &Settings) -> bool {
    status.just_enabled && plan_ready(status) && !settings.chatgpt_plan_seen
}

pub(super) fn signed_in_as(email: &str) -> String {
    if email.is_empty() {
        tr("Signed in").to_string()
    } else {
        tr("Signed in as {email}").replace("{email}", email)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_state_texts() {
        let st = |signed_in, plan_enabled, needs_reauth, signing_in| ChatGptStatus {
            signed_in,
            plan_enabled,
            needs_reauth,
            signing_in,
            ..Default::default()
        };
        let text = |s: ChatGptStatus| chatgpt_chip(&s).1;
        assert_eq!(text(st(false, false, false, false)), "Not signed in");
        assert_eq!(text(st(false, false, false, true)), "Signing in…");
        assert_eq!(text(st(false, false, true, false)), "Re-login required");
        assert_eq!(text(st(true, false, false, false)), "Plan disabled");
        assert_eq!(text(st(true, true, false, false)), "Subscription connected");
        assert_eq!(claude_chip(&ClaudeCliUi::CliMissing).1, "CLI missing");
        assert_eq!(claude_chip(&ClaudeCliUi::NotSignedIn).1, "Not signed in");
        assert_eq!(claude_chip(&ClaudeCliUi::Ready).1, "Ready");
        assert_eq!(signed_in_as("a@b.c"), "Signed in as a@b.c");
    }

    #[test]
    fn tests_never_start_a_sign_in_or_run_the_cli() {
        assert!(!sign_in(&memory_auth()));
        assert!(check_claude().is_none());
    }
}
