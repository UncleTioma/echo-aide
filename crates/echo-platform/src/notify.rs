use std::cell::RefCell;
use std::collections::VecDeque;

use windows::core::{Result, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

pub const AUMID: &str = crate::install::APP_AUMID;
const MAX_KEPT_TOASTS: usize = 16;
const NUDGE_TAG: &str = "echo-sync";
const NUDGE_GROUP: &str = "echo-internal";

thread_local! {
    static ACTIVE_TOASTS: RefCell<VecDeque<ToastNotification>> = const { RefCell::new(VecDeque::new()) };
}

pub fn is_registered() -> bool {
    let dir = crate::install::start_menu_programs_dir();
    is_registered_in(dir.as_deref(), crate::quiet::quiet())
}

fn is_registered_in(start_menu_dir: Option<&std::path::Path>, test_mode: bool) -> bool {
    if test_mode {
        return false;
    }
    let Some(dir) = start_menu_dir else {
        return false;
    };
    let lnk = dir.join(crate::install::SHORTCUT_NAME);
    if !lnk.is_file() {
        return false;
    }
    crate::icons::lnk::read(&lnk).is_some_and(|info| info.aumid == AUMID)
}

pub fn build_toast_xml(title: &str, body: &str) -> String {
    let mut out = String::with_capacity(192 + title.len() + body.len());
    out.push_str(r#"<toast activationType="foreground" duration="short"><visual>"#);
    out.push_str(r#"<binding template="ToastGeneric"><text hint-maxLines="1">"#);
    escape_xml_text(title, &mut out);
    out.push_str("</text><text>");
    escape_xml_text(body, &mut out);
    out.push_str(r#"</text></binding></visual>"#);
    out.push_str(r#"<audio src="ms-winsoundevent:Notification.Default" loop="false"/></toast>"#);
    out
}

pub fn build_nudge_toast_xml() -> String {
    let mut out = String::with_capacity(160);
    out.push_str(r#"<toast duration="short"><visual><binding template="ToastGeneric"><text>"#);
    escape_xml_text(echo_core::notifications::NUDGE_MARKER, &mut out);
    out.push_str(r#"</text></binding></visual><audio silent="true"/></toast>"#);
    out
}

pub fn escape_xml_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' => out.push_str("&#x9;"),
            '\r' => out.push_str("&#xD;"),
            '\n' => out.push('\n'),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
}

/// `SHQueryUserNotificationState`: 2 to 4 are fullscreen programs, games and presentations, 1 a locked
/// screen. "Do not disturb" of Windows 11 is not in it.
pub fn user_state() -> i32 {
    // SAFETY: a plain query without pointers of ours.
    unsafe { windows::Win32::UI::Shell::SHQueryUserNotificationState() }.map_or(0, |s| s.0)
}

pub fn show(title: &str, body: &str, on_activate: impl Fn() + Send + Sync + 'static) -> bool {
    if crate::quiet::quiet() {
        crate::quiet::blocked("toast", title, body);
        return false;
    }
    show_with_aumid(AUMID, title, body, on_activate).is_ok()
}

fn show_with_aumid(aumid: &str, title: &str, body: &str, on_activate: impl Fn() + Send + Sync + 'static) -> Result<()> {
    crate::windows::ensure_com();
    let xml = build_toast_xml(title, body);
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        on_activate();
        Ok(())
    }))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid))?;
    notifier.Show(&toast)?;
    ACTIVE_TOASTS.with(|list| {
        let mut list = list.borrow_mut();
        if list.len() >= MAX_KEPT_TOASTS {
            list.pop_front();
        }
        list.push_back(toast);
    });
    Ok(())
}

pub fn nudge_banner_cache() -> bool {
    if crate::quiet::quiet() || !is_registered() {
        return false;
    }
    nudge_banner_cache_with_aumid(AUMID).is_ok()
}

fn nudge_banner_cache_with_aumid(aumid: &str) -> Result<()> {
    crate::windows::ensure_com();
    let xml = build_nudge_toast_xml();
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    toast.SetSuppressPopup(true)?;
    let tag = HSTRING::from(NUDGE_TAG);
    let group = HSTRING::from(NUDGE_GROUP);
    toast.SetTag(&tag)?;
    toast.SetGroup(&group)?;
    let aumid_h = HSTRING::from(aumid);
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&aumid_h)?;
    notifier.Show(&toast)?;
    if let Ok(history) = ToastNotificationManager::History() {
        let _ = history.RemoveGroupedTagWithId(&tag, &group, &aumid_h);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_template_matches_foreground_short_with_default_sound() {
        let xml = build_toast_xml("Echo Aide: Timer finished!", "Tea");
        assert!(xml.starts_with(r#"<toast activationType="foreground" duration="short">"#));
        assert!(xml.contains(r#"<binding template="ToastGeneric">"#));
        assert!(xml.contains(r#"<text hint-maxLines="1">Echo Aide: Timer finished!</text><text>Tea</text>"#));
        assert!(xml.contains(r#"<audio src="ms-winsoundevent:Notification.Default" loop="false"/>"#));
        assert!(xml.ends_with("</toast>"));
    }

    #[test]
    fn xml_escapes_special_chars_ukrainian_and_control_bytes() {
        let title = r#"Ехо: <таймер> & "лапки" 'x'"#;
        let body = "Готово! ]]>\r\n\0$(throw 'x')";
        let xml = build_toast_xml(title, body);
        assert!(xml.contains("Ехо: &lt;таймер&gt; &amp; &quot;лапки&quot; &apos;x&apos;"));
        assert!(xml.contains("Готово! ]]&gt;&#xD;\n\u{FFFD}$(throw &apos;x&apos;)"));
        assert!(!xml.contains('\0'));
    }

    #[test]
    fn registration_is_false_without_shortcut_or_in_test_mode() {
        let missing = std::env::temp_dir().join("echo-notify-missing-dir");
        assert!(!is_registered_in(None, false));
        assert!(!is_registered_in(Some(&missing), false));
        assert!(!is_registered_in(Some(&missing), true));
    }

    #[test]
    fn nudge_xml_is_silent_with_fixed_marker() {
        let xml = build_nudge_toast_xml();
        assert!(xml.starts_with(r#"<toast duration="short">"#));
        assert!(xml.contains(r#"<binding template="ToastGeneric">"#));
        assert!(xml.contains(&format!("<text>{}</text>", echo_core::notifications::NUDGE_MARKER)));
        assert!(xml.contains(r#"<audio silent="true"/>"#));
        assert!(xml.ends_with("</toast>"));
    }

    #[test]
    fn nudge_is_blocked_in_test_mode() {
        assert!(!nudge_banner_cache());
    }
}
