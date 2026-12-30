//! What a screen reader says for the bar's buttons and the pill.

use crate::i18n::{tr, tr_args, trn};

/// "Firefox, 2 windows, active".
pub fn app_button(name: &str, windows: usize, active: bool, attention: bool) -> String {
    let mut out = name.to_string();
    let mut add = |part: &str| {
        out.push_str(", ");
        out.push_str(part);
    };
    if windows > 0 {
        add(&trn(windows as u64, "{n} window", "{n} windows"));
    }
    if active {
        add(tr("active"));
    }
    if attention {
        add(tr("needs attention"));
    }
    out
}

/// "Volume 40%, muted"; `volume` is 0..=1.
pub fn volume(volume: Option<f32>, muted: bool) -> String {
    let Some(v) = volume else { return format!("{}, {}", tr("Volume"), tr("Unavailable")) };
    let mut out = format!("{} {:.0}%", tr("Volume"), v * 100.0);
    if muted {
        out.push_str(", ");
        out.push_str(tr("muted"));
    }
    out
}

/// The quick settings button shows network, volume and battery as icons only.
pub fn quick_status(network: bool, volume_now: Option<f32>, muted: bool, battery: Option<u8>) -> String {
    let network = tr(if network { "Connected" } else { "Disconnected" });
    let mut parts = vec![tr("Quick panel").to_string(), network.to_string(), volume(volume_now, muted)];
    if let Some(level) = battery {
        parts.push(format!("{} {level}%", tr("Battery")));
    }
    parts.join(", ")
}

pub fn connect(device: &str, connect: bool) -> String {
    format!("{} {device}", tr(if connect { "Connect" } else { "Disconnect" }))
}

pub fn forget(network: &str) -> String {
    format!("{} {network}", tr("Forget"))
}

/// The finished or still streaming answer.
pub fn answer(text: &str, streaming: bool) -> String {
    match (text.is_empty(), streaming) {
        (true, _) => tr("Thinking").to_string(),
        (false, true) => tr_args("Answering: {text}", &[("text", text)]),
        (false, false) => tr_args("Answer: {text}", &[("text", text)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_button_says_its_windows_and_state() {
        assert_eq!(app_button("Firefox", 0, false, false), "Firefox");
        assert_eq!(app_button("Firefox", 1, true, false), "Firefox, 1 window, active");
        assert_eq!(app_button("Firefox", 2, false, true), "Firefox, 2 windows, needs attention");
    }

    #[test]
    fn volume_and_quick_status_are_read_as_text() {
        assert_eq!(volume(Some(0.4), false), "Volume 40%");
        assert_eq!(volume(Some(0.4), true), "Volume 40%, muted");
        assert_eq!(quick_status(true, Some(0.4), false, Some(82)), "Quick panel, Connected, Volume 40%, Battery 82%");
    }

    #[test]
    fn an_answer_says_whether_it_is_finished() {
        assert_eq!(answer("", true), "Thinking");
        assert_eq!(answer("Hi", true), "Answering: Hi");
        assert_eq!(answer("Hi", false), "Answer: Hi");
    }
}
