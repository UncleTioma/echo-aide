//! Offline pictures of the updates: `--render update-pill` (the notices and the quiet marks on the
//! pill), `update-menu`, `update-echo` (the pill's own panel), `update-window` (no bar) and the card as
//! `update-short`, `-long`, `-recording`, `-installed` or any state of `dialogs::sample_update`.

use std::path::Path;
use std::time::Duration;

use echo_core::i18n::{tr, tr_args};
use echo_core::pill::{Notification, Timer};
use echo_ui::{Input, Rect, Session, Theme};

use super::canvas::PainterCanvas;
use super::popups::update::Shown;
use super::view::{self, BarData, Msg, PanelKind};
use super::{dialogs, updater};

pub fn run(view: &str, path: &Path, theme: &Theme, scale: f32, data: BarData) -> Result<(), String> {
    let bytes = match view.trim_start_matches("update-") {
        "pill" => pills(theme, scale, data),
        "menu" => panel(theme, scale, data, PanelKind::BarMenu(echo_core::bar_menu::MenuOf::Bar, true)),
        "echo" => panel(theme, scale, data, PanelKind::Echo),
        kind => card(theme, scale, data, kind),
    }?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn picture(
    theme: &Theme,
    scale: f32,
    (w, h): (f32, f32),
    mut draw: impl FnMut(&mut PainterCanvas<'_, '_>) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let bg = theme.bar_bg;
    let mut result = Ok(());
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p);
        result = draw(&mut canvas);
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    result.map(|()| bytes)
}

fn card(theme: &Theme, scale: f32, mut data: BarData, kind: &str) -> Result<Vec<u8>, String> {
    let shown = if kind == "installed" { Shown::Installed } else { Shown::Offer };
    match kind {
        "installed" | "recording" => dialogs::sample_update("short")?,
        kind => dialogs::sample_update(kind)?,
    }
    let mut status = updater::status();
    if shown == Shown::Installed {
        status.installed = status.offer.take();
    }
    data.update.open(shown);
    // Text can only be measured while painting.
    picture(theme, scale, (8.0, 8.0), |canvas| {
        data.update.set(status.clone(), kind == "recording", theme, canvas);
        Ok(())
    })?;
    panel(theme, scale, data, PanelKind::Update)
}

fn panel(theme: &Theme, scale: f32, mut data: BarData, kind: PanelKind) -> Result<Vec<u8>, String> {
    data.pill.update_available = true;
    let (w, h) = match kind {
        PanelKind::BarMenu(of, update) => view::bar_menu_size(of, update),
        PanelKind::Update => super::popups::size(kind, &data).unwrap_or_default(),
        _ => (320, 262),
    };
    let size = (w as f32 + 8.0, h as f32 + 8.0);
    picture(theme, scale, size, |canvas| {
        let bounds = Rect::new(4.0, 4.0, size.0 - 8.0, size.1 - 8.0);
        Session::<Msg>::new().paint(canvas, theme, scale, &Input::default(), &[], bounds, |ui| {
            view::panel_mut(ui, &mut data, kind);
        });
        Ok(())
    })
}

fn pills(theme: &Theme, scale: f32, mut data: BarData) -> Result<Vec<u8>, String> {
    let version = |text| tr_args(text, &[("version", "9.9.0")]);
    let click = tr("Click to see what's new");
    let notices = [
        Some(format!("{}\n{click}", version("Echo {version} is here"))),
        Some(format!("{}\n{click}", version("Echo is now {version}"))),
        Some(format!("{}\n{}", tr("Echo was not updated"), tr("Click to see why"))),
        None,
        None,
    ];
    data.now = Duration::from_secs(10);
    data.pill.update_available = true;
    picture(theme, scale, (276.0, 8.0 + 48.0 * 6.0), |canvas| {
        let mut draw = |data: &BarData, at: Rect, compact: bool| {
            Session::<Msg>::new().paint(canvas, theme, scale, &Input::default(), &[], at, |ui| {
                let r = ui.remaining();
                view::draw_pill(ui, r, data, compact);
            });
        };
        for (i, notice) in notices.iter().enumerate() {
            data.pill.notifications =
                notice.iter().map(|t| Notification { text: t.clone(), expires_at: Duration::from_secs(60) }).collect();
            data.news = notice.clone().map(|t| (t, Shown::Offer));
            data.pill.timer = (i == 4).then_some(Timer { ends_at: Duration::from_secs(700), phase: None });
            draw(&data, Rect::new(8.0, 8.0 + i as f32 * 48.0, 260.0, 40.0), false);
        }
        data.pill.timer = None;
        draw(&data, Rect::new(8.0, 8.0 + 5.0 * 48.0, 44.0, 40.0), true);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::popups::update::UpdateMsg;
    use echo_ui::{Frame, RecordingCanvas};

    fn paint(bounds: Rect, draw: impl FnMut(&mut echo_ui::Ui<Msg>)) -> Frame<Msg> {
        let mut session = Session::new();
        session.paint(&mut RecordingCanvas::new(), &Theme::dark(), 1.0, &Input::default(), &[], bounds, draw);
        session.frame().clone()
    }

    fn card_frame(kind: &str, shown: Shown, recording: bool) -> Frame<Msg> {
        dialogs::sample_update(kind).unwrap();
        let mut data = BarData::default();
        data.update.open(shown);
        data.update.set(updater::status(), recording, &Theme::dark(), &mut RecordingCanvas::new());
        let (w, h) = crate::shell::popups::size(PanelKind::Update, &data).unwrap();
        assert!(h < 520, "{kind}: {h}");
        paint(Rect::new(0.0, 0.0, w as f32, h as f32), |ui| {
            view::panel_mut(ui, &mut data, PanelKind::Update);
        })
    }

    fn buttons(f: &Frame<Msg>) -> Vec<(String, Msg)> {
        f.hits.iter().filter_map(|h| Some((h.name.clone(), h.action.clone()?))).collect()
    }

    fn says(f: &Frame<Msg>, text: &str) -> bool {
        f.a11y_nodes.iter().any(|n| n.name.contains(text))
    }

    #[test]
    fn the_card_offers_installs_and_tells_what_went_wrong() {
        let update = |m| Msg::Update(m);
        let later = ("Later".to_string(), update(UpdateMsg::Close));
        let f = card_frame("short", Shown::Offer, false);
        assert_eq!(buttons(&f), [later.clone(), ("Update now".into(), update(UpdateMsg::Install))]);
        assert!(says(&f, "Echo 9.9.0") && says(&f, "You have") && says(&f, "23.4 MB") && says(&f, "Faster start"));

        let f = card_frame("short", Shown::Offer, true);
        assert_eq!(buttons(&f)[1].0, "Update after the recording");
        assert!(says(&f, "A recording is under way"));

        for (kind, text) in [
            ("downloading", "Downloading 42%"),
            ("verifying", "Checking the file…"),
            ("waiting", "Waiting for the recording to end…"),
        ] {
            let f = card_frame(kind, Shown::Offer, kind == "waiting");
            assert_eq!(buttons(&f), [("Close".to_string(), update(UpdateMsg::Close))], "{kind}");
            let bar = f.a11y_nodes.iter().find(|n| n.role == echo_ui::Role::ProgressBar).unwrap();
            assert_eq!(bar.name, text);
        }

        let f = card_frame("failed", Shown::Offer, false);
        assert_eq!(buttons(&f), [later, ("Try again".into(), update(UpdateMsg::Install))]);
        assert!(says(&f, "Update failed: the update server does not answer"));

        // Withdrawn while the card was open, and the card of the running version.
        for (kind, shown) in [("newest", Shown::Offer), ("newest", Shown::Installed)] {
            let f = card_frame(kind, shown, false);
            assert_eq!(buttons(&f), [("Close".to_string(), update(UpdateMsg::Close))]);
            assert!(says(&f, concat!("Echo ", env!("CARGO_PKG_VERSION"))));
        }
    }

    #[test]
    fn long_notes_scroll_inside_the_card() {
        let f = card_frame("long", Shown::Offer, false);
        let pane = f.hits.iter().find(|h| h.name == "What's new").unwrap();
        assert!(pane.scroll && pane.rect.h <= 281.0);
        let (last, close) = (pane.rect.bottom(), f.hits.iter().find(|h| h.name == "Later").unwrap().rect);
        assert!(close.y > last);
    }

    #[test]
    fn the_pill_tells_the_news_and_keeps_a_sign() {
        let pill = |data: &BarData, compact: bool| {
            let f = paint(Rect::new(0.0, 0.0, 260.0, 40.0), |ui| view::draw_pill(ui, ui.remaining(), data, compact));
            buttons(&f)
        };
        let has = |b: &[(String, Msg)], m: Msg| b.iter().any(|(_, a)| *a == m);
        let mut data = BarData { now: Duration::from_secs(10), ..BarData::default() };
        assert!(!has(&pill(&data, false), Msg::OpenUpdate));
        data.pill.update_available = true;
        let b = pill(&data, false);
        assert!(has(&b, Msg::OpenUpdate) && has(&b, Msg::Open(PanelKind::Echo)) && has(&b, Msg::OpenChat));
        assert!(!has(&pill(&data, true), Msg::OpenUpdate), "no room, only a dot");

        let text = "Echo 9.9.0 is here\nClick to see what's new".to_string();
        data.news = Some((text.clone(), Shown::Offer));
        assert_eq!(data.news_shown(), None, "not told yet, or over");
        data.pill.notifications.push(Notification { text, expires_at: Duration::from_secs(30) });
        assert_eq!(data.news_shown(), Some(Shown::Offer));
        let b = pill(&data, false);
        assert_eq!(b[0].0, "Echo 9.9.0 is here. Click to see what's new");
        assert!(!has(&b, Msg::OpenChat) && !has(&b, Msg::OpenUpdate) && has(&b, Msg::PillVoice));
        data.now = Duration::from_secs(31);
        assert_eq!(data.news_shown(), None);
    }

    #[test]
    fn installed_card_falls_back_to_release_notes_and_follows_language() {
        use echo_core::i18n::Language;
        use echo_core::update::{desk::Status, notes, UpdateManifest};

        let mut data = BarData::default();
        data.update.open(Shown::Installed);
        let mut paint_lang = |status: Status, lang: Language| {
            data.update.set_in(status, false, lang, &Theme::dark(), &mut RecordingCanvas::new());
            let (w, h) = crate::shell::popups::size(PanelKind::Update, &data).unwrap();
            paint(Rect::new(0.0, 0.0, w as f32, h as f32), |ui| {
                view::panel_mut(ui, &mut data, PanelKind::Update);
            })
        };

        let version = env!("CARGO_PKG_VERSION");
        let plain = |lang| {
            let mut md = echo_ui::Markdown::parse(notes::release_notes(version, lang).unwrap());
            md.layout(370.0, &Theme::dark(), &mut RecordingCanvas::new());
            md.plain_text()
        };
        let en_f = paint_lang(Status::default(), Language::En);
        assert_eq!(buttons(&en_f), [("Close".to_string(), Msg::Update(UpdateMsg::Close))]);
        assert!(says(&en_f, &format!("Echo {version}")));
        let expected_en = plain(Language::En);
        assert!(!expected_en.is_empty());
        assert!(says(&en_f, &expected_en));

        let uk_f = paint_lang(Status::default(), Language::Uk);
        let expected_uk = plain(Language::Uk);
        assert!(!expected_uk.is_empty());
        assert!(says(&uk_f, &expected_uk));

        let server = Status {
            installed: Some(UpdateManifest {
                version: version.into(),
                notes: "- Custom server note".into(),
                notes_uk: Some("- Серверний опис".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(says(&paint_lang(server.clone(), Language::En), "Custom server note"));
        assert!(says(&paint_lang(server, Language::Uk), "Серверний опис"));
    }

    #[test]
    fn the_menus_start_with_the_update() {
        let data = BarData::default();
        let (w, h) = view::bar_menu_size(echo_core::bar_menu::MenuOf::Bar, true);
        let kind = PanelKind::BarMenu(echo_core::bar_menu::MenuOf::Bar, true);
        let f = paint(Rect::new(0.0, 0.0, w as f32, h as f32), |ui| view::panel(ui, &data, kind));
        assert_eq!(buttons(&f)[0], ("Update Echo".into(), Msg::BarMenu(echo_core::bar_menu::BarMenuAction::Update)));
        assert_eq!(buttons(&f).len(), 5);
    }
}
