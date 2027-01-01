//! Windowless sample-data renders through the same view and PainterCanvas as the live bar.
use super::sample_icons::Glyph;
use super::settings_ui::SettingsPage;
use super::{
    canvas::PainterCanvas,
    chat::measure::{MeasureCanvas, Widths},
    view::{self, AppButton, BarData, Msg, PanelKind},
};
use echo_core::i18n::{set_language, Language};
use echo_ui::{Input, RecordingCanvas, Rect, Session, Theme};
use std::path::Path;

/// One screen with apps, the pill, a joined group and the system widgets.
fn sample_layout() -> echo_core::settings::BarLayout {
    let json = r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[
{"id":"start","type":"widget","at":0},{"id":"filesearch","type":"widget"},
{"id":"echo","type":"widget","at":0.3},{"id":"pinned","type":"widget"},
{"id":"clock","type":"widget","at":1},{"id":"quick_panel","type":"widget"},
{"id":"volume","type":"widget","variant":"slider"},{"id":"battery","type":"widget"},
{"id":"layout","type":"widget","joined":true},{"id":"weather","type":"widget"}]}}"#;
    echo_core::settings::import::parse(json).settings.bar_layout
}

/// The apps of every sample bar.
const APPS: [(&str, Glyph); 6] = [
    ("Files", Glyph::Folder),
    ("Terminal", Glyph::Terminal),
    ("Browser", Glyph::Globe),
    ("Editor", Glyph::Code),
    ("Music", Glyph::Note),
    ("Mail", Glyph::Mail),
];

/// The city of every weather sample.
fn city() -> &'static str {
    if echo_core::i18n::language() == Language::Uk {
        "Київ"
    } else {
        "Kyiv"
    }
}

pub fn sample_data() -> BarData {
    let system = echo_platform::system_widgets::Snapshot {
        volume: Some(0.64),
        muted: false,
        battery: Some(82),
        charging: false,
        battery_state: Some(echo_core::battery::from_power_status(0, 0, 82, 0, 8100)),
        network: true,
        wifi: true,
        layout: "UK".into(),
        layouts: vec![(0x0422, "UK".into()), (0x0409, "EN".into())],
        date: (2026, 12, 26, 6),
    };
    let mut data = BarData {
        clock: "14:32".into(),
        system,
        apps: APPS
            .iter()
            .enumerate()
            .map(|(i, (name, _))| AppButton {
                key: (*name).into(),
                name: (*name).into(),
                icon: Some(echo_ui::ImageId(i as u32)),
                pinned: false,
                active: i == 3,
                running: true,
                attention: i == 1,
                windows: vec![(i as u64 + 1, (*name).into())],
            })
            .collect(),
        weather: Some(format!("☁️ -1° · {}", city())),
        layout: sample_layout(),
        ..BarData::default()
    };
    for (i, (_, glyph)) in APPS.iter().enumerate() {
        data.images.insert(echo_ui::ImageId(i as u32), glyph.image());
    }
    data
}

pub fn run(view: &str, path: &Path, options: &[String]) -> Result<(), String> {
    let mut scale = 1.0f32;
    let mut light = false;
    let mut midnight = false;
    let mut uk = false;
    if view == "settings" || view.starts_with("settings-") || view == "wizard" {
        return super::dialogs::render(view, path, options);
    }
    if view == "privacy" {
        return super::privacy::render(path, options);
    }
    if view == "recordings" {
        return super::recordings::render(path, options);
    }
    // A chat window of another size and with another model's name.
    let (mut size, mut model) = (None, None);
    for option in options {
        match option.as_str() {
            value if value.starts_with("size=") && view.starts_with("chat") => {
                let (w, h) = value[5..].split_once('x').ok_or("invalid render size")?;
                let side = |s: &str| s.parse::<f32>().ok().filter(|v| (100.0..=4000.0).contains(v));
                size = Some((side(w).ok_or("invalid render size")?, side(h).ok_or("invalid render size")?));
            }
            value if value.starts_with("model=") && view.starts_with("chat") => model = Some(&value[6..]),
            "stubs" if view == "bar" => {}
            "marks" if matches!(view, "gallery" | "bar-menu") => super::feature_marks::preview("1.0.0"),
            "light" => light = true,
            "midnight" => midnight = true,
            "uk" => uk = true,
            value if value.starts_with("query=") && matches!(view, "spotlight" | "spotlight-slash") => {}
            "widget" if view == "spotlight-slash" => {}
            "empty" | "long" if view == "bar-pill-focused" => {}
            value if value.starts_with("scale=") => {
                scale = value[6..].parse().map_err(|_| "invalid render scale")?;
                if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
                    return Err("render scale must be between 0.5 and 4".into());
                }
            }
            _ => return Err(format!("unknown render option '{option}'")),
        }
    }
    set_language(if uk { Language::Uk } else { Language::En });
    let theme = match () {
        () if midnight => Theme::midnight(),
        () if light => Theme::light(),
        () => Theme::dark(),
    };
    let chat = match view {
        "chat" => Some(ChatShot::Conversation),
        "chat-empty" => Some(ChatShot::Empty),
        "chat-hub-sudoku-m" => Some(ChatShot::HubSudoku(echo_core::hub::Size::Wide)),
        "chat-hub-sudoku-l" => Some(ChatShot::HubSudoku(echo_core::hub::Size::Large)),
        "chat-hub-all-edit" => Some(ChatShot::HubAllEdit),
        "chat-hub" | "chat-hub-drag" => Some(ChatShot::Hub(false)),
        "chat-hub-edit-drag" => Some(ChatShot::Hub(true)),
        "chat-hub-edit" | "chat-hub-edit-bottom" => Some(ChatShot::Hub(true)),
        "chat-hub-evening"
        | "chat-hub-rain"
        | "chat-hub-snow"
        | "chat-hub-all"
        | "chat-hub-all-bottom"
        | "chat-hub-bottom"
        | "chat-hub-player-idle"
        | "chat-hub-player-echo"
        | "chat-hub-player-chooser"
        | "chat-hub-player-other"
        | "chat-hub-player-gone" => Some(ChatShot::Hub(false)),
        "chat-noai" => Some(ChatShot::NoAi),
        "chat-plan" => Some(ChatShot::Plan),
        "chat-attach" => Some(ChatShot::Attach),
        "chat-suggest" => Some(ChatShot::Suggest),
        "chat-history" => Some(ChatShot::History),
        "chat-drawer-left" => Some(ChatShot::Drawer("calculator")),
        "chat-drawer-left-map" => Some(ChatShot::Drawer("map")),
        "chat-drawer-left-sudoku" => Some(ChatShot::Drawer("sudoku")),
        "chat-drawer-right" => Some(ChatShot::Drawer("currency")),
        "chat-drawer-right-news" | "popup-news" => Some(ChatShot::Drawer("news")),
        "chat-drawer-right-weather" => Some(ChatShot::Drawer("weather")),
        "chat-screen" => Some(ChatShot::Drawer("screen")),
        "chat-screen-shot" => Some(ChatShot::Drawer("screen-shot")),
        "chat-model-menu" => Some(ChatShot::ModelMenu),
        "chat-model-menu-partial" => Some(ChatShot::ModelMenuPartial),
        "chat-aliases" => Some(ChatShot::Aliases("")),
        "chat-aliases-hover" => Some(ChatShot::Aliases("hover")),
        "chat-aliases-tooltip" => Some(ChatShot::Aliases("tooltip")),
        "chat-aliases-list" => Some(ChatShot::Aliases("list")),
        "chat-aliases-confirm" => Some(ChatShot::Aliases("confirm")),
        "chat-aliases-menu" => Some(ChatShot::Aliases("menu")),
        "chat-aliases-form" => Some(ChatShot::Aliases("form")),
        "chat-aliases-errors" => Some(ChatShot::Aliases("errors")),
        "chat-aliases-advanced" => Some(ChatShot::Aliases("advanced")),
        "chat-widgets" => Some(ChatShot::Widgets),
        "chat-news" => Some(ChatShot::News),
        _ => None,
    };
    if let Some(shot) = chat {
        if matches!(shot, ChatShot::Hub(_)) && size.is_none() {
            size = Some((1470.0, 1048.0));
        }
        let shot = match view {
            "chat-hub-evening" => ChatShot::HubEvening,
            "chat-hub-drag" => ChatShot::HubDrag(false),
            "chat-hub-edit-drag" => ChatShot::HubDrag(true),
            "chat-hub-snow" => ChatShot::HubSnow,
            "chat-hub-rain" => ChatShot::HubRain,
            "chat-hub-bottom" => ChatShot::HubBottom,
            "chat-hub-all" => ChatShot::HubAll,
            "chat-hub-all-bottom" => ChatShot::HubAllBottom,
            "chat-hub-edit-bottom" => ChatShot::HubEditBottom,
            "chat-hub-player-idle" => ChatShot::HubPlayer(0),
            "chat-hub-player-echo" => ChatShot::HubPlayer(1),
            "chat-hub-player-chooser" => ChatShot::HubPlayer(2),
            "chat-hub-player-other" => ChatShot::HubPlayer(3),
            "chat-hub-player-gone" => ChatShot::HubPlayer(4),
            _ => shot,
        };
        return render_chat_window(path, &theme, scale, shot, None, size, model);
    }
    if view == "chat-docs" {
        return render_chat_docs(path, &theme, scale);
    }
    if view == "widgets" {
        return super::widgets::sample::render(path, &theme, scale);
    }
    if view == "widget-sudoku" {
        return super::widgets::sudoku::render(path, &theme, scale);
    }
    if view == "widget-map" {
        return super::widgets::map::render(path, &theme, scale);
    }
    if matches!(view, "alias-form" | "workflow-form") {
        let mode = if view == "alias-form" {
            echo_core::alias_form::FormMode::Alias
        } else {
            echo_core::alias_form::FormMode::Workflow
        };
        let mut panel = super::alias_form_view::sample_panel(mode);
        // The chat popover is painted with the chat's theme.
        let theme = if view == "alias-form" { super::chat::chat_theme(&theme) } else { theme };
        let (pw, ph) = panel.size_dip();
        let (w, h) = (pw as f32, ph as f32);
        let bg = theme.popup_solid;
        let border = theme.border;
        let bytes = echo_gfx::render_png(w, h, scale, None, |p| {
            let card = echo_gfx::Rect::new(0.5, 0.5, w - 1.0, h - 1.0);
            p.fill_rounded_rect(card, 16.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
            p.stroke_rounded_rect(card, 16.0, 1.0, echo_gfx::Color::rgba(border.r, border.g, border.b, border.a))?;
            let mut session = Session::<()>::new();
            let rect = Rect::new(0.0, 0.0, w, h);
            let mut last = Vec::new();
            let mut widths = Widths::new();
            for _ in 0..2 {
                let events = session.step(&Input::default());
                let mut canvas =
                    MeasureCanvas { record: RecordingCanvas::new(), dwrite: p.dwrite(), widths: &mut widths };
                session.paint(&mut canvas, &theme, scale, &Input::default(), &events, rect, |ui| {
                    let _ = panel.paint(ui, rect, ());
                });
                last = canvas.record.ops;
            }
            let mut painter = PainterCanvas::new(p);
            super::canvas::replay(&last, &mut painter);
            painter.error.map_or(Ok(()), Err)
        })
        .map_err(|e| e.to_string())?;
        return std::fs::write(path, bytes).map_err(|e| e.to_string());
    }
    if view == "spotlight" || view == "spotlight-slash" {
        let default_q = if view == "spotlight-slash" { "/" } else { super::spotlight_worker::sample_query() };
        let query = options.iter().find_map(|o| o.strip_prefix("query=")).unwrap_or(default_q);
        let widget = if view == "spotlight-slash" && options.iter().any(|o| *o == "widget") {
            let sample = super::widgets::sample::all()
                .into_iter()
                .find(|w| matches!(w, echo_core::widgets::Widget::Weather { .. }))
                .unwrap_or(echo_core::widgets::Widget::Calculator {
                    expression: "2+2".into(),
                    result: Some("4".into()),
                });
            Some(super::spotlight::LiveWidget { prompt: "/weather".into(), widget: sample, scroll: 0.0 })
        } else {
            None
        };
        let mut state =
            super::spotlight::State { rows: super::spotlight_worker::sample(query), widget, ..Default::default() };
        state.text.insert(query);
        // The pictures come the way the worker sends them: after the rows, by what each row asks for.
        let icons = super::row_icons::wanted(&state.rows)
            .into_iter()
            .filter_map(|icon| Some((icon.clone(), sample_icon(&icon)?)))
            .collect();
        state.icons.add(icons, &state.rows);
        let bg = theme.popup_solid;
        let bytes = echo_gfx::render_png(super::spotlight::WIDTH, super::spotlight::HEIGHT, scale, None, |p| {
            let card = echo_gfx::Rect::new(0.5, 0.5, super::spotlight::WIDTH - 1.0, super::spotlight::HEIGHT - 1.0);
            p.fill_rounded_rect(card, 16.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
            let border = theme.border;
            p.stroke_rounded_rect(card, 16.0, 1.0, echo_gfx::Color::rgba(border.r, border.g, border.b, border.a))?;
            // Recorded first, as the live window does: the view and the pictures share the state.
            let mut widths = Widths::new();
            let mut ops = MeasureCanvas { record: RecordingCanvas::new(), dwrite: p.dwrite(), widths: &mut widths };
            let mut session = Session::<super::spotlight::Msg>::new();
            session.paint(
                &mut ops,
                &theme,
                scale,
                &Input::default(),
                &[],
                Rect::new(0.0, 0.0, super::spotlight::WIDTH, super::spotlight::HEIGHT),
                |ui| {
                    super::spotlight::view(ui, &mut state);
                },
            );
            let mut canvas = PainterCanvas::new(p).with_images(&state.icons.images);
            super::canvas::replay(&ops.record.ops, &mut canvas);
            canvas.error.map_or(Ok(()), Err)
        })
        .map_err(|e| e.to_string())?;
        return std::fs::write(path, bytes).map_err(|e| e.to_string());
    }
    if matches!(view, "clipboard-choice" | "clipboard-choice-kept") {
        return super::dialogs::render_clipboard(path, &theme, scale, view.ends_with("kept"));
    }
    if view.starts_with("clipboard") || view.starts_with("shelf") {
        return super::clip::render::run(view, path, &theme, scale);
    }
    if view == "pill-voice" {
        return super::pill_render::voice(path, &theme, scale);
    }
    if view == "pill-widget" {
        return super::pill_render::widget(path, &theme, scale);
    }
    if view == "pill-volume-levels" {
        return super::pill_render::volume_levels(path, &theme, scale);
    }
    if view == "math" {
        return super::math_render::run(path, &theme, scale);
    }
    if matches!(view, "pill" | "pill-answer" | "pill-fallback") {
        return super::pill_render::run(view != "pill", view == "pill-fallback", path, &theme, scale);
    }
    let mut data = sample_data();
    if !uk {
        data.system.layout = "EN".into();
    }
    if view == "pill-win-notification" {
        let items = sample_notifications(&mut data, uk);
        let first = items.first().ok_or("no sample notifications")?;
        let notif = echo_core::notifications::WindowsNotification {
            id: first.item.id,
            aumid: first.item.aumid.clone(),
            app_name: first.item.app_name.clone(),
            title: first.item.title.clone(),
            body: first.item.body.clone(),
            extra: 2,
        };
        let card_w = super::pill_notif::WIDTH as f32;
        let card_h = super::pill_notif::height_for(&notif, |s, st| s.chars().count() as f32 * st.size * 0.55) as f32;
        let pill_w = 236.0;
        let pill_h = 44.0;
        let gap = 8.0;
        let margin = 12.0;
        let (w, h) = (card_w + 2.0 * margin, card_h + gap + pill_h + 2.0 * margin);
        let bg = theme.bar_bg;
        let images = data.images.clone();
        let logo = data.notifications.card_logo(&notif.aumid);
        let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
            let mut canvas = PainterCanvas::new(p).with_images(&images);
            let mut session = Session::<Msg>::new();
            let card_r = Rect::new(margin, margin, card_w, card_h);
            let pill_r = Rect::new(margin + (card_w - pill_w) / 2.0, card_r.bottom() + gap, pill_w, pill_h);
            session.paint(&mut canvas, &theme, scale, &Input::default(), &[], Rect::new(0.0, 0.0, w, h), |ui| {
                super::pill_notif::draw(ui, card_r, &notif, logo);
                view::draw_pill(ui, pill_r, &data, false);
            });
            canvas.error.map_or(Ok(()), Err)
        })
        .map_err(|e| e.to_string())?;
        return std::fs::write(path, bytes).map_err(|e| e.to_string());
    }
    // The newest copy: `pill-copy-shot` on the pill, `popup-copy-shot` its preview.
    let copy = view.strip_prefix("popup-copy-").or_else(|| view.strip_prefix("pill-copy-"));
    if let Some(name) = copy {
        super::clip::render::card(name, &mut data).ok_or("unknown copy")?;
    }
    let pill_view = view.strip_prefix("pill-").filter(|_| copy.is_none());
    if let Some(state) = pill_view {
        use echo_core::pill::{Notification, Recording, Timer, Volume};
        use std::time::Duration;
        data.now = Duration::from_secs(10);
        match state {
            "idle" => {}
            "error" => data.pill.error = Some(echo_core::i18n::tr("Unavailable").into()),
            "listening" => data.pill.listening = Some(0.65),
            "thinking" => data.pill.thinking = true,
            "answering" => data.pill.answering = Some(echo_core::i18n::tr("Echo").into()),
            "recording" => {
                data.pill.recording = Some(Recording {
                    started_at: Duration::ZERO,
                    paused_at: None,
                    paused_total: Duration::ZERO,
                    mic: 0.6,
                    system: 0.4,
                })
            }
            "volume" => {
                data.pill.volume = Some(Volume { value: 0.64, changed_at: data.now });
                data.volume_motion = super::pill_volume::VolumeMotion::settled(Some(0.64));
            }
            "timer" | "timer-finishing" => {
                data.pill.timer = Some(Timer {
                    ends_at: data.now + Duration::from_secs(if state == "timer" { 125 } else { 5 }),
                    phase: None,
                })
            }
            "notification" => data.pill.notifications.push(Notification {
                text: echo_core::i18n::tr("Update available").into(),
                expires_at: data.now + Duration::from_secs(60),
            }),
            "update" => data.pill.update_available = true,
            "clipboard-offer" | "clipboard-kept" => {
                use echo_core::clip::intro::Notice;
                let notice = if state.ends_with("offer") { Notice::Offer } else { Notice::Kept };
                let (title, detail) = super::clip::choice::notice_text(notice);
                let text = format!("{title}\n{detail}");
                data.clip_news = Some(text.clone());
                let expires_at = data.now + Duration::from_secs(20);
                data.pill.notifications.push(Notification { text, expires_at });
            }
            _ => return Err(format!("unknown pill state '{state}'")),
        }
    }
    if view.starts_with("update-") {
        return super::update_render::run(view, path, &theme, scale, data);
    }
    if view == "bar-stubs" || (view == "bar" && options.iter().any(|o| o == "stubs")) {
        return super::bar_tools::render(path, &theme, scale);
    }
    if view == "bar-downloads" {
        return downloads_faces(path, &theme, scale, data);
    }
    if view == "bar-music" {
        return super::music_render::bars(path, &theme, scale, data);
    }
    if view.starts_with("bar-speedtest") && !view.contains("menu") {
        let done = super::speed_face::render(view, path, &theme, scale, data);
        return done.unwrap_or_else(|| Err(format!("unknown render view '{view}'")));
    }
    if view == "bar-long" {
        return render_bar(path, &theme, scale, data, None, true);
    }
    // The clipboard and shelf buttons; `-drop` while something is dragged over the pill.
    if matches!(view, "bar-clip" | "bar-clip-drop") {
        data.clip = super::clip::BarClip { shelf: 3, open: None, over: (view == "bar-clip-drop").then_some(true) };
        return render_bar(path, &theme, scale, data, None, false);
    }
    if let Some(variant) = view.strip_prefix("bar-weather-") {
        let variant = if variant == "now" { "chip" } else { variant };
        data.weather_card.now = Some(super::popups::weather::sample_now());
        for e in data.layout.entries.iter_mut().filter(|e| e.id == "weather") {
            e.variant = variant.into();
        }
        return weather_faces(path, &theme, scale, data);
    }
    if view == "bar" {
        return render_bar(path, &theme, scale, data, None, false);
    }
    if view == "bar-plugged" {
        data.system.battery = Some(80);
        data.system.charging = false;
        data.system.battery_state = Some(echo_core::battery::from_power_status(1, 0, 80, 0, u32::MAX));
        return render_bar(path, &theme, scale, data, None, false);
    }
    if view == "bar-notifications" {
        if let Some(pos) = data.layout.entries.iter().position(|e| e.id == "echo") {
            data.layout.entries.insert(
                pos + 1,
                echo_core::settings::BarEntry {
                    id: "notifications".into(),
                    r#type: "widget".into(),
                    ..Default::default()
                },
            );
        }
        sample_notifications(&mut data, uk);
        data.notifications.unread = 3;
        return render_bar(path, &theme, scale, data, None, false);
    }
    // The bar with the pointer resting on a button (its popup open) or on the weather.
    if view == "bar-tooltip" {
        return render_bar(path, &theme, scale, data, Some(PanelKind::Password), false);
    }
    if view == "bar-tooltip-weather" {
        data.weather_tooltip = Some(if uk { "Київ, Похмуро" } else { "Kyiv, Overcast" }.into());
        return render_bar(path, &theme, scale, data, Some(PanelKind::Weather), false);
    }
    if view == "bar-pill-focused" {
        // `empty` shows the placeholder, `long` a draft that scrolls.
        let draft = match options.iter().find(|o| matches!(o.as_str(), "empty" | "long")).map(String::as_str) {
            Some("empty") => "",
            Some("long") if uk => "Яка погода завтра у Львові та чи брати парасолю?",
            Some("long") => "What is the weather tomorrow, and do I need an umbrella?",
            _ if uk => "погода у Львові",
            _ => "weather in Lviv",
        };
        let typed = echo_core::textbox::TextBox::from_text(draft);
        data.ask = echo_core::pill_input::inline::FieldView::of(&typed, true, false);
        return render_bar(path, &theme, scale, data, None, false);
    }
    if view == "bar-quota" {
        return render_quota(path, &theme, scale, data);
    }
    if view == "bar-faces" {
        return render_faces(path, &theme, scale, data);
    }
    if view == "bar-bench" {
        return super::bar_bench::run(&theme, scale, data);
    }
    if view == "gallery" {
        return render_gallery(path, &theme, scale, data);
    }
    if view == "bar-edit-group" {
        return super::bar_group_render::render(path, &theme, scale, data);
    }
    if matches!(view, "bar-edit" | "bar-edit-menu") {
        return render_edit(path, &theme, scale, data, view == "bar-edit-menu");
    }
    if matches!(
        view,
        "bar-actions"
            | "bar-timer"
            | "bar-aliases"
            | "bar-recorder"
            | "bar-recorder-live"
            | "bar-recorder-live-note"
            | "bar-recorder-busy"
    ) {
        super::actions_view::sample(&mut data);
    }
    if view == "bar-aliases-menu" {
        super::actions_view::sample(&mut data);
        data.actions.aliases_panel.open_row_menu(0, echo_ui::Point::new(150.0, 90.0));
    }
    let panel = match view {
        "popup-volume" | "popup-volume-muted" => {
            data.system.volume = Some(0.64);
            data.system.muted = view.ends_with("muted");
            Some(PanelKind::Volume)
        }
        "popup-music" => {
            super::actions_view::sample(&mut data);
            Some(PanelKind::Music)
        }
        "popup-sysload" => {
            fake_readings(&mut data);
            data.readings.cores = Some(16);
            data.readings.ram_bytes = Some((21_800_000_000, 34_000_000_000));
            data.readings.disks = vec![
                ("C:".into(), 640_000_000_000, 1_000_000_000_000),
                ("D:".into(), 1_900_000_000_000, 2_000_000_000_000),
            ];
            Some(PanelKind::SystemLoad)
        }
        "app-preview" => {
            data.apps[0].windows = vec![(1, "Downloads".into()), (2, "Documents - a long folder name".into())];
            Some(PanelKind::App(0))
        }
        "app-menu" => {
            data.menu = Some(sample_menu());
            Some(PanelKind::AppMenu(0))
        }
        "bar-menu" => Some(PanelKind::BarMenu(echo_core::bar_menu::MenuOf::Bar, false)),
        "bar-speedtest-menu" | "bar-speedtest-menu-running" => super::speed_face::panel(view, &mut data),
        _ if super::music_render::panel(view, &mut data).is_some() => super::music_render::panel(view, &mut data),
        _ if copy.is_some() => view.starts_with("popup-").then_some(PanelKind::Card),
        "bar-actions" => None,
        "bar-timer" => Some(PanelKind::Timer),
        "popup-timer" => {
            data.actions.timer.long_break_every = 4;
            data.actions.timer.auto_advance = true;
            Some(PanelKind::Timer)
        }
        "popup-password" | "popup-passphrase" => {
            data.password.current = "QzwYh_NdAj9XA;vT".into();
            data.password.history = vec![data.password.current.clone()];
            if view == "popup-passphrase" {
                data.password.mode = echo_core::widgets::password::PassMode::Passphrase;
                data.password.current = "Apple-River-Stone-Cloud-42".into();
                data.password.history = vec![data.password.current.clone(), "Lamp-Moon-Salt-Wind-17".into()];
            }
            Some(PanelKind::Password)
        }
        "popup-calculator" => {
            super::bar_tools::sample(&mut data);
            Some(PanelKind::Calculator)
        }
        "popup-ipcalc" => Some(PanelKind::IpCalc),
        "popup-ipcalc-invalid" => {
            data.tools.ip.set_input("not-an-ip");
            Some(PanelKind::IpCalc)
        }
        "popup-ipcalc-pages" => {
            data.tools.ip.apply_preset("10.0.0.1", 16);
            data.tools.ip.set_split_prefix(26);
            Some(PanelKind::IpCalc)
        }
        "popup-projects" | "popup-projects-ide" | "popup-projects-setup" | "popup-projects-folders" => {
            super::bar_tools::sample(&mut data);
            data.tools.card.picker = view == "popup-projects-ide";
            if view == "popup-projects-folders" {
                data.tools.card.editing = true;
                data.tools.card.roots = vec![r"D:\Projects".into(), r"C:\Users\you\Documents\Side projects".into()];
            }
            if view == "popup-projects-setup" {
                data.tools.card.preferred.clear();
                data.tools.card.recent.clear();
            }
            Some(PanelKind::Projects)
        }
        "popup-calendar" => {
            data.system.date = (2026, 12, 26, 6);
            Some(PanelKind::Calendar)
        }
        "popup-calendar-events"
        | "popup-calendar-empty"
        | "popup-calendar-many"
        | "popup-calendar-connect"
        | "popup-calendar-error"
        | "popup-calendar-offline"
        | "popup-calendar-settings"
        | "popup-calendar-new"
        | "popup-calendar-pending" => {
            sample_calendar(&mut data, view, uk);
            Some(PanelKind::Calendar)
        }
        "bar-aliases" | "bar-aliases-menu" => Some(PanelKind::Aliases),
        "bar-recorder" => {
            data.actions.recorder = echo_core::bar_actions::RecorderChip::Idle;
            Some(PanelKind::Recorder)
        }
        // `-note`: with the warning about a microphone that is gone.
        "bar-recorder-live" | "bar-recorder-live-note" => {
            let note = echo_core::i18n::tr("Saved microphone is not connected — using Windows default");
            let lines = if uk {
                ["Я: почнімо з плану на тиждень", "Співрозмовник: перший пункт готовий"]
            } else {
                ["Me: let us start with the plan", "Speaker: the first item is ready"]
            };
            data.actions.recorder_view = super::actions_view::RecorderView {
                draft_lines: lines.map(String::from).into(),
                notes: view.ends_with("-note").then(|| note.into()).into_iter().collect(),
                system_audio: true,
                active_id: "20260401-101500-a1b2".into(),
                mic_level: 0.2,
                system_level: 0.1,
                ..Default::default()
            };
            data.actions.recorder = echo_core::bar_actions::RecorderChip::Recording { secs: 754 };
            Some(PanelKind::Recorder)
        }
        "bar-recorder-busy" => {
            data.actions.recorder = echo_core::bar_actions::RecorderChip::Transcribing { percent: 40 };
            data.actions.recorder_view.transcribing = Some(super::actions_view::TranscribingView {
                id: "20260401-101500-a1b2".into(),
                title: super::actions_view::recording_titles()[0].into(),
                percent: 40,
            });
            Some(PanelKind::Recorder)
        }
        "calendar" | "bar-calendar" => Some(PanelKind::Calendar),
        "volume" | "bar-volume" => Some(PanelKind::Volume),
        "keyboard" => Some(PanelKind::Keyboard),
        "network" => Some(PanelKind::Network),
        "popup-notifications" => {
            sample_notifications(&mut data, uk);
            Some(PanelKind::Notifications)
        }
        "popup-notifications-empty" => {
            data.notifications.enabled = true;
            Some(PanelKind::Notifications)
        }
        "popup-notifications-denied" => {
            data.notifications.enabled = true;
            data.notifications.access_denied = true;
            Some(PanelKind::Notifications)
        }
        "popup-downloads" => {
            super::bar_tools::sample(&mut data);
            Some(PanelKind::Downloads)
        }
        "popup-downloads-empty" => {
            data.tools.downloads = echo_core::downloads::DownloadsData {
                status: echo_core::downloads::DownloadsStatus::Ready,
                folder: Some(r"C:\Users\you\Downloads".into()),
                ..Default::default()
            };
            Some(PanelKind::Downloads)
        }
        // `-idle`, `-metered`, `-running`, `-ping`, `-result`, `-vpn`, `-error`, `-history`.
        _ if view.starts_with("popup-network-") => {
            data.system.network = true;
            data.speed = super::popups::speed_sample(view.trim_start_matches("popup-network-"));
            Some(PanelKind::Network)
        }
        // The battery chip alone on a bar: `-details`, `-low`, `-saver`.
        "bar-battery" | "bar-battery-details" | "bar-battery-low" | "bar-battery-saver" => {
            let (percent, saver) = match view {
                "bar-battery-low" => (9, 0),
                "bar-battery-saver" => (45, 1),
                _ => (62, 0),
            };
            data.system.battery = Some(percent);
            data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, percent, saver, 8100));
            data.layout.entries = vec![echo_core::settings::BarEntry {
                id: "battery".into(),
                r#type: "widget".into(),
                variant: if view.ends_with("details") { "details" } else { "chip" }.into(),
                ..Default::default()
            }];
            None
        }
        "battery" | "popup-battery" => {
            data.system.battery = Some(62);
            data.system.charging = false;
            data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 62, 0, 8100));
            Some(PanelKind::Battery)
        }
        "popup-battery-charging" => {
            data.system.battery = Some(82);
            data.system.charging = true;
            data.system.battery_state = Some(echo_core::battery::from_power_status(1, 8, 82, 0, u32::MAX));
            Some(PanelKind::Battery)
        }
        "popup-battery-plugged" => {
            data.system.battery = Some(80);
            data.system.charging = false;
            data.system.battery_state = Some(echo_core::battery::from_power_status(1, 0, 80, 0, u32::MAX));
            Some(PanelKind::Battery)
        }
        "popup-battery-saver" => {
            data.system.battery = Some(45);
            data.system.charging = false;
            data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 45, 1, 5400));
            Some(PanelKind::Battery)
        }
        "popup-battery-critical" => {
            data.system.battery = Some(4);
            data.system.charging = false;
            data.system.battery_state = Some(echo_core::battery::from_power_status(0, 4, 4, 1, 300));
            Some(PanelKind::Battery)
        }
        "popup-battery-desktop" => {
            data.system.battery = None;
            data.system.charging = false;
            data.system.battery_state = Some(echo_core::battery::from_power_status(1, 128, 255, 0, u32::MAX));
            Some(PanelKind::Battery)
        }
        "popup-battery-unavailable" => {
            data.system.battery = None;
            data.system.charging = false;
            data.system.battery_state = Some(echo_core::battery::from_power_status(255, 255, 255, 0, u32::MAX));
            Some(PanelKind::Battery)
        }
        "popup-quota-claude" | "popup-quota-none" | "popup-quota-waiting" => {
            fake_quota(&mut data);
            if !view.ends_with("claude") {
                data.readings.quota[0] = Default::default();
            }
            if view.ends_with("waiting") {
                data.readings.quota[0].error =
                    echo_core::i18n::tr("The numbers come after the first answer of Claude Code in a terminal").into();
            }
            Some(PanelKind::Quota(0))
        }
        "weather"
        | "popup-weather"
        | "popup-weather-day"
        | "popup-weather-week"
        | "popup-weather-edit"
        | "popup-weather-error"
        | "popup-weather-stale"
        | "popup-weather-empty" => {
            let has = |o: &str| view.ends_with(o);
            let card = &mut data.weather_card;
            card.now = (!has("empty")).then(|| super::popups::weather::Now {
                city: city().into(),
                condition: if uk { "Похмуро" } else { "Overcast" }.into(),
                temp: -1.0,
                code: 3,
                // The sample bar shows a cloud at 21:14.
                is_day: false,
                humidity: 92,
                wind: 6.3,
                stale: has("stale"),
                ..super::popups::weather::Now::default()
            });
            if has("edit") || has("error") {
                card.edit = Some(echo_core::textbox::TextBox::from_text(city()));
                card.error = has("error").then_some("City not found");
            }
            if has("day") || has("week") {
                card.forecast = echo_core::weather::Forecast::variant(if has("day") { "day" } else { "week" });
                card.now = Some(super::popups::weather::sample_now());
            }
            Some(PanelKind::Weather)
        }
        "popup-wifi"
        | "popup-bluetooth"
        | "popup-quick_toggles"
        | "quick"
        | "quick-displays"
        | "quick-displays-many"
        | "quick-slide"
        | "quick-page2"
        | "quick-wifi"
        | "quick-wifi-denied"
        | "quick-password"
        | "quick-bluetooth"
        | "quick-bluetooth-back" => {
            use super::quick_view::View;
            data.quick = super::quick_view::sample();
            let displays = &mut data.quick.state.displays;
            match view {
                "quick-displays-many" => {
                    let long = "Ultra wide curved monitor with a very long name 34 inch";
                    displays[1].name = long.into();
                    for id in 2..5 {
                        displays.push(echo_core::quick::Display {
                            id: format!("ddc:{id}"),
                            name: long.into(),
                            level: 100,
                        });
                    }
                }
                "quick-displays" => {}
                // The usual PC has one.
                _ => displays.truncate(1),
            }
            match view {
                // Halfway from the first page to the second, as the spring passes there.
                "quick-slide" => (data.quick.page, data.quick.preview) = (1, Some(0.5)),
                "quick-page2" => data.quick.page = 1,
                "quick-wifi" | "popup-wifi" => data.quick.open(View::Wifi),
                "quick-wifi-denied" => {
                    use echo_core::quick::{Network, Wifi};
                    let saved = |ssid: &str, signal, connected| Network {
                        ssid: ssid.into(),
                        signal,
                        secured: false,
                        connected,
                        saved: true,
                        auth: Default::default(),
                    };
                    data.quick.open(View::Wifi);
                    data.quick.state.wifi = Wifi {
                        radio: Some(true),
                        denied: true,
                        networks: vec![
                            saved("Home 5G", 60, true),
                            saved("Office", 0, false),
                            saved("Studio", 0, false),
                            saved("Workshop", 0, false),
                            saved("Guest", 0, false),
                            saved("Library", 0, false),
                        ],
                    };
                }
                "quick-bluetooth" | "popup-bluetooth" => data.quick.open(View::Bluetooth),
                "quick-bluetooth-back" => {
                    data.quick.open(View::Bluetooth);
                    data.quick.error = Some(super::quick_worker::DEVICE_CAME_BACK);
                }
                "quick-password" => {
                    data.quick.ask_password("Cafe".into());
                    data.quick.typed("correct horse");
                }
                _ => {}
            }
            Some(PanelKind::Quick)
        }
        _ if pill_view.is_some() => None,
        _ => return Err(format!("unknown render view '{view}'")),
    };
    let (w, h) = if panel == Some(PanelKind::Quick) {
        let (w, h) = super::quick_view::size_dip(&data);
        (w as f32 + 8.0, h as f32 + 8.0)
    } else if panel == Some(PanelKind::Keyboard) {
        let (w, h) = super::quick_view::keyboard_size_dip(&data);
        (w as f32 + 8.0, h as f32 + 8.0)
    } else if panel == Some(PanelKind::Aliases) {
        let (w, h) = data.actions.aliases_panel.size_dip();
        (w as f32 + 8.0, h as f32 + 8.0)
    } else if panel == Some(PanelKind::Recorder) {
        let (w, h) = super::actions_view::recorder_panel_size(&data.actions);
        (w as f32 + 8.0, h as f32 + 8.0)
    } else if view == "app-preview" {
        echo_core::bar_apps::preview_size(2)
    } else if let Some(menu) = data.menu.as_ref().filter(|_| view == "app-menu") {
        (echo_core::bar_apps::MENU_WIDTH, echo_core::bar_apps::menu_rows(&menu.items).0)
    } else if panel == Some(PanelKind::Card) {
        let (w, h) = super::clip::pill::panel_size(&data);
        (w as f32, h as f32)
    } else if let Some(PanelKind::BarMenu(of, update)) = panel {
        let (mw, mh) = view::bar_menu_size(of, update);
        (mw as f32 + 8.0, mh as f32 + 8.0)
    } else if let Some((pw, ph)) = panel.and_then(|k| super::popups::size(k, &data)) {
        (pw as f32 + 8.0, ph as f32 + 8.0)
    } else if panel == Some(PanelKind::Volume) {
        let (w, h) = view::VOLUME_SIZE_DIP;
        (w as f32 + 8.0, h as f32 + 8.0)
    } else if panel.is_some() {
        (320.0, 262.0)
    } else if pill_view.is_some() {
        (260.0, 48.0)
    } else if view == "bar-actions" {
        (1500.0, 48.0)
    } else {
        (1100.0, 48.0)
    };
    let bg = theme.bar_bg;
    let images = data.images.clone();
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&images);
        let mut session = Session::<Msg>::new();
        session.paint(
            &mut canvas,
            &theme,
            scale,
            &Input::default(),
            &[],
            Rect::new(4.0, 4.0, w - 8.0, h - 8.0),
            |ui| {
                if let Some(kind) = panel {
                    view::panel_mut(ui, &mut data, kind);
                } else if pill_view.is_some() {
                    view::pill(ui, &data);
                } else {
                    view::bar(ui, &data, false, 0.0, 0.0);
                }
            },
        );
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn sample_notifications(data: &mut BarData, uk: bool) -> Vec<echo_core::notifications::StoredNotification> {
    use echo_core::notifications::{AppNotification, StoredNotification};
    let now_ms = 1_795_000_000_000i64;
    data.notifications.enabled = true;
    data.notifications.now_ms = now_ms;
    let mut next_id = 100u32;
    let mut reg_logo = |aumid: &str, glyph: Glyph| {
        let id = echo_ui::ImageId(next_id);
        next_id += 1;
        data.images.insert(id, glyph.image());
        data.notifications.logos.insert(aumid.to_string(), id);
    };
    reg_logo("Sample.Mail", Glyph::Mail);
    reg_logo("Sample.Code", Glyph::Code);
    reg_logo("Sample.Browser", Glyph::Globe);

    let items = vec![
        StoredNotification {
            item: AppNotification {
                id: 1,
                aumid: "Sample.Mail".into(),
                app_name: if uk { "Пошта".into() } else { "Mail".into() },
                title: if uk {
                    "Рахунок за березень готовий".into()
                } else {
                    "March statement is ready".into()
                },
                body: if uk {
                    "Натисніть, щоб переглянути підсумок витрат за місяць і квитанцію.".into()
                } else {
                    "Click to open your monthly spending summary and downloadable PDF receipt.".into()
                },
                created_at_ms: now_ms - 120_000,
            },
            unread: true,
        },
        StoredNotification {
            item: AppNotification {
                id: 2,
                aumid: "Sample.Code".into(),
                app_name: "VS Code".into(),
                title: if uk {
                    "Збірка завершилася успішно".into()
                } else {
                    "Build finished cleanly".into()
                },
                body: if uk {
                    "Усі 42 тести пройдено без помилок.".into()
                } else {
                    "All 42 checks passed with 0 warnings.".into()
                },
                created_at_ms: now_ms - 15 * 60_000,
            },
            unread: true,
        },
        StoredNotification {
            item: AppNotification {
                id: 3,
                aumid: "Sample.Browser".into(),
                app_name: if uk { "Браузер".into() } else { "Browser".into() },
                title: if uk { "Оновлення безпеки".into() } else { "Security update".into() },
                body: if uk {
                    "Перезапустіть браузер, щоб застосувати виправлення.".into()
                } else {
                    "Restart to apply the latest security patch.".into()
                },
                created_at_ms: now_ms - 3 * 3_600_000,
            },
            unread: false,
        },
    ];
    data.notifications.items = items.clone();
    data.notifications.unread = items.iter().filter(|s| s.unread).count();
    items
}

/// Drawn pictures for the made-up apps and files; a Windows tool shows its real icon.
fn sample_icon(icon: &echo_core::spotlight::RowIcon) -> Option<std::sync::Arc<echo_platform::icons::IconBitmap>> {
    use super::sample_icons::{folder, sheet};
    use echo_core::spotlight::RowIcon;
    Some(std::sync::Arc::new(match icon {
        RowIcon::Own(target) if target.ends_with("map.exe") => Glyph::Globe.bitmap(),
        RowIcon::Own(target) => {
            let known = |name: &str| target.ends_with(&format!("{}.exe", name.to_lowercase()));
            APPS.iter().find(|(name, _)| known(name))?.1.bitmap()
        }
        RowIcon::Type(ext) => sheet(match ext.as_str() {
            ".pdf" => [226.0, 74.0, 70.0],
            ".docx" => [58.0, 122.0, 222.0],
            ".jpg" => [40.0, 170.0, 130.0],
            _ => [140.0, 146.0, 158.0],
        }),
        RowIcon::Folder => folder(),
        RowIcon::Tool(id) => {
            let file = echo_core::system_tools::by_id(id)?.icon_file()?;
            echo_platform::icons::extract::from_file(&file, 0, 96)?
        }
    }))
}

fn sample_calendar(data: &mut BarData, view: &str, uk: bool) {
    use echo_brain::feeds::ical::Problem;
    use echo_core::ics::{Date, Event, LocalTime};

    data.system.date = (2026, 12, 30, 3);
    data.clock = "14:32".into();
    let d = |day: u16| Date::new(2026, 12, day);
    let lt = |day: u16, h: u16, m: u16| LocalTime { date: d(day), minute: h * 60 + m };
    let ev = |title: &str, loc: &str, all_day, start, end| Event {
        title: title.into(),
        location: loc.into(),
        all_day,
        start,
        end,
    };
    let name = if uk { "Робота" } else { "Work" };
    let base_events = vec![
        ev(if uk { "Зимові канікули" } else { "Winter break" }, "", true, lt(30, 0, 0), lt(31, 0, 0)),
        ev(if uk { "Дейлі команди" } else { "Team standup" }, "Google Meet", false, lt(30, 9, 30), lt(30, 10, 30)),
        ev(
            if uk { "Огляд дизайну" } else { "Design review" },
            if uk { "Кімната 3" } else { "Room 3" },
            false,
            lt(30, 14, 0),
            lt(30, 15, 0),
        ),
        ev(if uk { "Нічне розгортання" } else { "Overnight deploy" }, "", false, lt(30, 22, 0), lt(31, 9, 0)),
        ev(if uk { "Планування" } else { "Planning" }, "", false, lt(28, 11, 0), lt(28, 12, 0)),
        ev(if uk { "Реліз" } else { "Release" }, "", false, lt(29, 15, 0), lt(29, 16, 0)),
        ev(if uk { "Синхронізація" } else { "Sync" }, "", false, lt(29, 17, 0), lt(29, 17, 30)),
        ev(
            if uk { "Новий рік" } else { "New Year's Eve" },
            "",
            true,
            lt(31, 0, 0),
            LocalTime { date: Date::new(2027, 1, 1), minute: 0 },
        ),
    ];

    match view {
        "popup-calendar-events" => data.calendar.set_sample(name, base_events, data.system.date),
        "popup-calendar-empty" => {
            let other_days = vec![
                ev(if uk { "Реліз" } else { "Release" }, "", false, lt(29, 15, 0), lt(29, 16, 0)),
                ev(
                    if uk { "Новий рік" } else { "New Year's Eve" },
                    "",
                    true,
                    lt(31, 0, 0),
                    LocalTime { date: Date::new(2027, 1, 1), minute: 0 },
                ),
            ];
            data.calendar.set_sample(name, other_days, data.system.date);
        }
        "popup-calendar-many" => {
            let mut many = vec![ev(
                if uk { "Весь день на конференції" } else { "Conference day" },
                if uk { "Київ" } else { "Kyiv" },
                true,
                lt(30, 0, 0),
                lt(31, 0, 0),
            )];
            let titles = if uk {
                [
                    "Ранкова кава",
                    "Дейлі з розробкою",
                    "",
                    "Дзвінок із клієнтом",
                    "Обід",
                    "Огляд архітектури",
                    "Перевірка PR",
                    "Підсумки тижня",
                ]
            } else {
                [
                    "Morning coffee",
                    "Engineering standup",
                    "",
                    "Client check-in",
                    "Lunch break",
                    "Architecture review",
                    "PR reviews",
                    "Weekly wrap-up",
                ]
            };
            for (i, title) in titles.into_iter().enumerate() {
                let h = 9 + i as u16;
                many.push(ev(title, if i % 2 == 0 { "Meet" } else { "" }, false, lt(30, h, 0), lt(30, h, 45)));
            }
            data.calendar.set_sample(name, many, data.system.date);
        }
        "popup-calendar-connect" => {
            data.calendar.open_connect();
        }
        "popup-calendar-error" => {
            data.calendar.open_connect();
            data.calendar.form_input =
                echo_core::textbox::TextBox::from_text("https://calendar.google.com/calendar/ical/secret123/basic.ics");
            data.calendar.form_error = Some("No calendar at this link");
        }
        "popup-calendar-offline" => {
            data.calendar.set_sample(name, base_events, data.system.date);
            data.calendar.problem = Some(Problem::Offline);
            data.calendar.updated_hhmm = Some("14:05".into());
        }
        "popup-calendar-settings" => {
            data.calendar.set_sample(name, base_events, data.system.date);
            data.calendar.open_settings();
        }
        "popup-calendar-new" => {
            data.calendar.set_sample(name, base_events, data.system.date);
            data.calendar.open_new_event(data.system.date, &data.clock);
        }
        "popup-calendar-pending" => {
            data.calendar.set_sample(name, base_events, data.system.date);
            let title = if uk { "Дзвінок із командою" } else { "Team sync" };
            data.calendar.add_sample_pending(title, lt(30, 16, 0), lt(30, 17, 0), false);
        }
        _ => {}
    }
}

fn sample_menu() -> super::app_buttons::AppMenu {
    use echo_core::apps::{AppGroup, Identity, Window};
    let group = AppGroup {
        name: "Terminal".into(),
        identity: Identity { exe_path: r"C:\Tools\terminal.exe".into(), ..Default::default() },
        windows: vec![Window::default()],
        ..Default::default()
    };
    let jump = echo_core::app_menu::JumpListItem {
        label: "New tab".into(),
        target: "terminal.exe".into(),
        category: "Tasks".into(),
        ..Default::default()
    };
    let items = echo_core::app_menu::build_app_menu(&group, &[jump]);
    super::app_buttons::AppMenu { key: group.key, items }
}

/// The widgets of the reference screenshot, in its order.
fn reference_layout() -> echo_core::settings::BarLayout {
    let json = r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[
{"id":"music","type":"widget","variant":"full","at":0},
{"id":"start","type":"widget","at":0.4765},{"id":"filesearch","type":"widget"},
{"id":"terminal","type":"widget"},{"id":"echo","type":"widget"},
{"id":"timer","type":"widget","variant":"pomodoro"},{"id":"password","type":"widget"},
{"id":"crypto","type":"widget","at":1},{"id":"projects","type":"widget"},
{"id":"aliases","type":"widget","variant":"button"},{"id":"tray","type":"widget"},
{"id":"weather","type":"widget","variant":"chip"},{"id":"quick_panel","type":"widget"},
{"id":"layout","type":"widget"},{"id":"clock","type":"widget","variant":"digital"}]}}"#;
    echo_core::settings::import::parse(json).settings.bar_layout
}

/// The bar at the size of the reference screenshot (1697x67 DIP; `scale=1.5` gives 2545x100).
fn render_bar(
    path: &Path,
    theme: &Theme,
    scale: f32,
    mut data: BarData,
    hover: Option<PanelKind>,
    long: bool,
) -> Result<(), String> {
    let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
    super::actions_view::sample(&mut data);
    data.layout = reference_layout();
    if data.clip.shelf > 0 {
        let entry =
            |id: &str| echo_core::settings::BarEntry { id: id.into(), r#type: "widget".into(), ..Default::default() };
        data.layout.entries.extend(["clipboard", "shelf"].map(entry));
    }
    data.clock = "21:14".into();
    // Three pinned and three running apps, so the divider between them shows.
    let before_pill = data.layout.entries.iter().position(|e| e.id == "echo").unwrap_or(0);
    let pinned = echo_core::settings::BarEntry { id: "pinned".into(), r#type: "widget".into(), ..Default::default() };
    data.layout.entries.insert(before_pill, pinned);
    for (i, app) in data.apps.iter_mut().enumerate() {
        app.pinned = i < 3;
        app.running = i != 1;
        app.attention = i == 5;
    }
    data.readings.crypto =
        Some(echo_core::bar_faces::Crypto { coin: "ETH".into(), price: 1575.0, quote: "USD".into(), change: 0.2 });
    data.actions.timer.chip = None;
    if long {
        // The longest ticker and the detailed weather face.
        data.readings.crypto = Some(echo_core::bar_faces::Crypto {
            coin: "BTC".into(),
            price: 104_250.0,
            quote: "USD".into(),
            change: -12.35,
        });
        for e in data.layout.entries.iter_mut().filter(|e| e.id == "weather") {
            e.variant = "details".into();
        }
        data.weather_detail = Some(format!("↓-5° ↑1° · {}", if uk { "Похмуро" } else { "Overcast" }));
        data.weather_tooltip = Some(if uk { "Київ, Похмуро" } else { "Kyiv, Overcast" }.into());
    }
    // Only a popup button is lit: the weather never was.
    data.actions.open = hover.filter(|&k| k == PanelKind::Password);
    let (w, h) = (2545.0 / 1.5, 100.0 / 1.5);
    // The desktop above the bar, as in the screenshot.
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(0.1, 0.1, 0.11, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&data.images);
        let strip = Rect::new(0.0, 14.0 / 3.0, w, 64.0);
        {
            use echo_ui::Canvas;
            canvas.fill_rrect(strip, 12.0, theme.bar_bg);
            canvas.stroke_rrect(strip, 12.0, 1.0, theme.line);
        }
        let mut session = Session::<Msg>::new();
        session.paint(&mut canvas, theme, scale, &Input::default(), &[], strip, |ui| {
            view::bar(ui, &data, false, 0.0, 0.0);
        });
        let target = hover.and_then(|k| session.frame().hits.iter().find(|h| h.action == Some(Msg::Open(k))));
        if let Some(center) = target.map(|h| h.rect.center()) {
            // The real path: rest the pointer there until the delay is over.
            let at = echo_ui::Point::new(center.x + 4.0, center.y);
            let _ = session.step(&Input::at(at).at_time(0));
            let _ = session.step(&Input::at(at).at_time(echo_ui::TOOLTIP_DELAY_MS));
            if let Some((_, text)) = session.tooltip.visible() {
                use super::popups::tooltip;
                use echo_ui::Canvas;
                let style = echo_ui::TextStyle::new(12.0, 400);
                let (tw, th) = tooltip::size(canvas.measure_text(text, &style).x);
                let (x, y) = echo_core::bar_tooltip::place((at.x, at.y), (tw, th), (0.0, 0.0, w, h), false, 1.0);
                tooltip::paint(&mut canvas, Rect::new(x, y, tw, th), text, theme.kind);
            }
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// Every live widget in every variant with made-up readings, the icon-only bar and the tray popup.
fn render_faces(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    use echo_core::settings::{variants, BarEntry, BarLayout};
    const IDS: [&str; 15] = [
        "clock",
        "weather",
        "battery",
        "volume",
        "cpu",
        "ram",
        "gpu",
        "network",
        "ping",
        "hardware",
        "quota_claude",
        "quota_chatgpt",
        "currency",
        "password",
        "tray",
    ];
    fake_readings(&mut data);
    let layout = |row: usize| BarLayout {
        entries: IDS
            .iter()
            .enumerate()
            .map(|(i, id)| BarEntry {
                id: (*id).into(),
                r#type: "widget".into(),
                at: (i == 0).then_some(0.0),
                variant: variants(id).get(row).or(variants(id).last()).map_or_else(String::new, |v| (*v).into()),
                ..Default::default()
            })
            .collect(),
        ..BarLayout::default()
    };
    let (w, rows) = (1500.0f32, 3usize);
    let h = (rows + 1) as f32 * 50.0 + 278.0;
    let bg = theme.bar_bg;
    let mut frames: Vec<(BarData, Rect)> = Vec::new();
    for row in 0..=rows {
        // The last strip is short, so the bar shows icons and rings only.
        let width = if row == rows { 699.0 } else { w - 8.0 };
        let shown = BarData {
            clock: data.clock.clone(),
            system: data.system.clone(),
            weather: data.weather.clone(),
            weather_detail: data.weather_detail.clone(),
            readings: data.readings.clone(),
            layout: layout(row.min(rows - 1)),
            ..BarData::default()
        };
        frames.push((shown, Rect::new(4.0, 6.0 + row as f32 * 50.0, width, 40.0)));
    }
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&data.images);
        for (shown, at) in &frames {
            Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], *at, |ui| {
                view::bar(ui, shown, false, 0.0, 0.0);
            });
        }
        let (pw, ph) = super::bar_tray::size_dip(data.tray.len(), data.tray_menu.is_some());
        let popup = Rect::new(4.0, h - 266.0, pw as f32, ph as f32);
        Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], popup, |ui| {
            view::panel(ui, &data, PanelKind::Tray);
        });
        // A program that does not answer: our own menu under the icons.
        let mut quiet = BarData { tray: data.tray.clone(), ..BarData::default() };
        quiet.tray_menu = quiet.tray.first().map(|b| super::bar_tray::TrayMenu {
            id: b.id.clone(),
            name: b.name.clone(),
            exe: b.exe.clone(),
        });
        let (mw, mh) = super::bar_tray::size_dip(quiet.tray.len(), true);
        let popup = Rect::new(popup.right() + 16.0, popup.y, mw as f32, mh as f32);
        Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], popup, |ui| {
            view::panel(ui, &quiet, PanelKind::Tray);
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn fake_readings(data: &mut BarData) {
    data.weather_detail = Some(format!("↓-5° ↑1° · {}", if city() == "Kyiv" { "Overcast" } else { "Похмуро" }));
    data.readings = echo_core::bar_faces::Readings {
        cpu: Some(37.0),
        ram: Some(68.0),
        gpu: Some(12.0),
        down: Some(3.4 * 1024.0 * 1024.0),
        up: Some(120.0 * 1024.0),
        ping_ms: Some(24),
        quota: Default::default(),
        rate: Some(("USD".into(), 41.5, "UAH".into())),
        crypto: None,
        ..Default::default()
    };
    fake_quota(data);
    data.tray = data
        .apps
        .iter()
        .map(|a| super::bar_tray::TrayButton {
            id: a.name.clone(),
            name: a.name.clone(),
            exe: String::new(),
            icon: a.icon,
        })
        .collect();
}

fn fake_quota(data: &mut BarData) {
    use echo_core::quota_view::{Quota, Window};
    let now = 1_795_000_000;
    let window = |id: &str, label: &str, remaining, hours: i64| Window {
        id: id.into(),
        label: label.into(),
        remaining,
        resets_at: Some(now + hours * 3600 + 300),
        minutes: 0,
    };
    let quota = |plan: &str, windows| Quota {
        available: true,
        plan: plan.into(),
        windows,
        updated_at: Some(now),
        ..Quota::default()
    };
    data.quota = super::quota_view::QuotaCard { now, tz_offset: 7200, busy: false };
    data.readings.quota = [
        quota("", vec![window("five_hour", "", 72.0, 2), window("seven_day", "", 31.0, 50)]),
        quota("plus", vec![window("primary", "", 64.0, 3)]),
        Quota::default(),
    ];
}

/// The quota widgets alone: every tier and no data as rings and chips, the two-ring look's
/// pairs, a vertical bar and a whole bar.
fn render_quota(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    use echo_core::quota_view::{Quota, Window};
    let columns: [Option<f64>; 5] = [Some(72.0), Some(31.0), Some(12.0), Some(0.0), None];
    // Percent left in (5 hours, week): both low use, each one alone high, full, one missing, none.
    let pairs: [(Option<f64>, Option<f64>); 8] = [
        (Some(88.0), Some(76.0)),
        (Some(12.0), Some(80.0)),
        (Some(80.0), Some(12.0)),
        (Some(0.0), Some(0.0)),
        (Some(30.0), Some(35.0)),
        (Some(45.0), None),
        (None, Some(31.0)),
        (None, None),
    ];
    let pair = |five: Option<f64>, week: Option<f64>| {
        let windows: Vec<Window> = [("five_hour", "primary", five), ("seven_day", "secondary", week)]
            .into_iter()
            .filter_map(|(claude, _, left)| Some(Window { id: claude.into(), remaining: left?, ..Window::default() }))
            .collect();
        if windows.is_empty() {
            return [Quota::default(), Quota::default(), Quota::default()];
        }
        let mut codex = windows.clone();
        for w in &mut codex {
            w.id = if w.id == "five_hour" { "primary" } else { "secondary" }.into();
        }
        let quota = |windows| Quota { available: true, windows, ..Quota::default() };
        [quota(windows), quota(codex), Quota::default()]
    };
    let entry = |id: &str| echo_core::settings::BarEntry {
        id: id.into(),
        r#type: "widget".into(),
        variant: "rings".into(),
        ..Default::default()
    };
    let (w, h) = (460.0, 6.0 * 46.0 + 56.0 + 56.0);
    let bg = theme.bar_bg;
    let mut faces: Vec<(Rect, usize, &str, bool, [Quota; 3])> = Vec::new();
    for (col, left) in columns.iter().enumerate() {
        let q = left.map_or_else(Quota::default, |remaining| Quota {
            available: true,
            windows: vec![Window { id: "a".into(), remaining, ..Window::default() }],
            ..Quota::default()
        });
        let q = [q.clone(), q.clone(), q];
        for provider in 0..3 {
            let at = Rect::new(6.0 + col as f32 * 48.0, 6.0 + provider as f32 * 46.0, 38.0, 40.0);
            faces.push((at, provider, "ring", false, q.clone()));
        }
        if col < 3 {
            faces.push((Rect::new(260.0, 6.0 + col as f32 * 46.0, 80.0, 40.0), col, "chip", false, q.clone()));
        }
    }
    for (col, &(five, week)) in pairs.iter().enumerate() {
        for provider in 0..2 {
            let at = Rect::new(6.0 + col as f32 * 48.0, 144.0 + provider as f32 * 46.0, 38.0, 40.0);
            faces.push((at, provider, "rings", false, pair(five, week)));
        }
        // As the compact and the vertical bar give it.
        let at = Rect::new(6.0 + col as f32 * 48.0, 236.0, 40.0, 36.0);
        faces.push((at, col % 2, "rings", true, pair(five, week)));
    }
    data.layout.entries = vec![entry("quota_claude"), entry("quota_chatgpt")];
    data.layout.entries[0].at = Some(0.0);
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p);
        for (at, provider, variant, compact, q) in &faces {
            data.readings.quota = q.clone();
            Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], *at, |ui| {
                let r = ui.remaining();
                super::quota_view::face(ui, &data, *provider, variant, r, *compact);
            });
        }
        // The whole bar, as laid out and painted by the bar itself.
        data.readings.quota = pair(Some(38.0), Some(12.0));
        data.readings.quota[1] = pair(Some(82.0), Some(55.0))[1].clone();
        for (row, ids) in [["quota_claude", "quota_chatgpt"], ["quota_chatgpt", "quota_claude"]].iter().enumerate() {
            data.layout.entries = ids.iter().map(|id| entry(id)).collect();
            data.layout.entries[0].at = Some(0.0);
            data.layout
                .entries
                .insert(0, echo_core::settings::BarEntry { at: Some(0.5), variant: String::new(), ..entry("start") });
            data.layout.entries.push(echo_core::settings::BarEntry {
                at: Some(1.0),
                variant: "digital".into(),
                ..entry("clock")
            });
            let at = Rect::new(4.0, 282.0 + row as f32 * 50.0, 392.0, 44.0);
            Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], at, |ui| {
                view::bar(ui, &data, false, 0.0, 0.0);
            });
        }
        data.layout.entries = vec![entry("quota_claude"), entry("quota_chatgpt")];
        data.layout.entries[0].at = Some(0.0);
        let at = Rect::new(404.0, 4.0, 48.0, h - 8.0);
        Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], at, |ui| {
            view::bar(ui, &data, true, 0.0, 0.0);
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// Edit mode: the gallery above the bar, a widget selected and another one in the air.
fn render_edit(path: &Path, theme: &Theme, scale: f32, mut data: BarData, menu: bool) -> Result<(), String> {
    use super::gallery_view::SIZE_DIP;
    data.edit = Some(echo_core::bar_edit::edit::EditState {
        selected: Some("battery".into()),
        // `ECHO_EDIT_DRAG=600` moves the dragged widget there; `none` shows the handles at rest.
        drag: match std::env::var("ECHO_EDIT_DRAG").ok().as_deref() {
            Some("none") => None,
            v => Some(("weather".into(), v.and_then(|v| v.parse().ok()).unwrap_or(122.0))),
        },
        grab: (40.0, 90.0),
        resizing: std::env::var_os("ECHO_EDIT_RESIZE").is_some(),
        ..Default::default()
    });
    // The options of the second widget of a group, with a change to take back.
    if menu {
        use echo_core::bar_edit::edit::{apply, EditMsg};
        if let Some(mut state) = data.edit.take() {
            state.drag = None;
            apply(&mut data.layout, &mut state, &EditMsg::Mode("autohide"));
            let widgets = data.layout.entries.iter().filter(|e| e.r#type == "widget" && e.id != "echo");
            // `ECHO_EDIT_MENU=single|music|group`: a widget of its own, or the grip of its group.
            let show = std::env::var("ECHO_EDIT_MENU").unwrap_or_default();
            let id = widgets.clone().find(|e| e.joined).or_else(|| widgets.clone().next()).map(|e| e.id.clone());
            let id = match show.as_str() {
                "single" | "music" => {
                    let mut own = echo_core::settings::BarEntry::default();
                    (own.id, own.r#type, own.at) =
                        (if show == "music" { "music" } else { "timer" }.into(), "widget".into(), Some(0.25));
                    let id = own.id.clone();
                    data.layout.entries.retain(|e| e.id != id);
                    data.layout.entries.insert(0, own);
                    Some(id)
                }
                _ => id,
            };
            let open = if show == "group" { EditMsg::OpenGroupMenu } else { EditMsg::OpenMenu };
            apply(&mut data.layout, &mut state, &open(id.unwrap_or_default(), 0.3));
            data.edit = Some(state);
        }
    }
    let (w, gallery) = (SIZE_DIP.0 as f32 + 8.0, 695.0);
    let h = gallery + 56.0;
    let bg = theme.bar_bg;
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&data.images);
        let panel = Rect::new((w - SIZE_DIP.0 as f32) / 2.0, 4.0, SIZE_DIP.0 as f32, gallery);
        Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], panel, |ui| {
            view::panel(ui, &data, PanelKind::Gallery);
        });
        let strip = Rect::new(4.0, gallery + 12.0, w - 8.0, 40.0);
        Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], strip, |ui| {
            view::bar(ui, &data, false, 0.0, 0.0);
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// `ECHO_GALLERY_DRAG=hint|remove|group|pill|screen`: a widget of the bar held over the page.
fn drag_sample(data: &mut BarData) {
    use echo_core::bar_edit::release::Release;
    let (Ok(show), Some(edit)) = (std::env::var("ECHO_GALLERY_DRAG"), data.edit.as_mut()) else { return };
    let id = if show == "pill" { "echo" } else { "weather" };
    edit.drag = Some((id.into(), 0.0));
    edit.group = show == "group";
    edit.aim = match show.as_str() {
        "remove" | "group" => Release::Remove,
        "pill" => Release::Cancel,
        "screen" => Release::Screen(1),
        _ => Release::OnBar,
    };
}

/// The widgets page at the size of the reference screenshot (`scale=1.5` gives 1680x1042),
/// with a hovered Recorder; `ECHO_GALLERY_SCROLL` scrolls it.
fn render_gallery(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    data.layout = reference_layout();
    data.layout.entries.push(echo_core::settings::BarEntry {
        id: "pinned".into(),
        r#type: "widget".into(),
        ..Default::default()
    });
    data.layout
        .entries
        .insert(8, echo_core::settings::BarEntry { r#type: "spacer".into(), page: true, ..Default::default() });
    data.layout.main_screen = 1;
    let scroll: f32 = std::env::var("ECHO_GALLERY_SCROLL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let state = echo_core::bar_edit::edit::EditState { bar_length: 1100.0, ..Default::default() };
    state.scroll.set(scroll);
    state.scroll_max.set(f32::MAX);
    data.edit = Some(state);
    drag_sample(&mut data);
    if std::env::var_os("ECHO_GALLERY_BENCH").is_some() {
        bench_gallery(theme, scale, &data)?;
    }
    let (w, h) = (1120.0f32, 694.67);
    let bytes = echo_gfx::render_png(w, h, scale, None, |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&data.images);
        Session::<Msg>::new().paint(
            &mut canvas,
            theme,
            scale,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, w, h),
            |ui| {
                view::panel(ui, &data, PanelKind::Gallery);
            },
        );
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// Prints the cost of one gallery frame (record, then paint offscreen) at full panel size.
fn bench_gallery(theme: &Theme, scale: f32, data: &BarData) -> Result<(), String> {
    const FRAMES: u32 = 60;
    let (w, h) = (1120.0f32, 860.0);
    let gfx = echo_gfx::Gfx::new().map_err(|e| e.to_string())?;
    for (name, step) in [("still", 0.0f32), ("scrolling", 20.0)] {
        let mut session = Session::<Msg>::new();
        let (mut record, mut paint, mut count) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0);
        for i in 0..=FRAMES {
            if let Some(edit) = &data.edit {
                edit.scroll.set(step * i as f32);
            }
            let start = std::time::Instant::now();
            let mut list = super::canvas::MeasuredCanvas::new(&gfx);
            session.paint(&mut list, theme, scale, &Input::default(), &[], Rect::new(0.0, 0.0, w, h), |ui| {
                view::panel(ui, data, PanelKind::Gallery);
            });
            let list = list.rec;
            let recorded = start.elapsed();
            echo_gfx::render_raster(w, h, scale, None, |p| {
                let mut canvas = PainterCanvas::new(p).with_images(&data.images);
                super::canvas::replay(&list.ops, &mut canvas);
                canvas.error.map_or(Ok(()), Err)
            })
            .map_err(|e| e.to_string())?;
            // The first frame warms the caches.
            if i > 0 {
                record += recorded;
                paint += start.elapsed() - recorded;
                count = list.ops.len();
            }
        }
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0 / f64::from(FRAMES);
        println!("{name}: record {:.2} ms, paint {:.2} ms, {count} ops", ms(record), ms(paint));
    }
    bench_scroll_layer(&gfx, theme, scale, data, (w, h))?;
    Ok(())
}

/// A wheel step with the list in its own layer: record, split, compare; the list itself is
/// painted once and repainted only where hover changed it.
fn bench_scroll_layer(
    gfx: &echo_gfx::Gfx,
    theme: &Theme,
    scale: f32,
    data: &BarData,
    size: (f32, f32),
) -> Result<(), String> {
    use super::damage::{damage, Damage};
    use super::scroll_layer::split;
    const STEPS: u32 = 20;
    let bounds = Rect::new(0.0, 0.0, size.0, size.1);
    let mut session = Session::<Msg>::new();
    let mut last: Option<Vec<echo_ui::DrawOp>> = None;
    let (mut total, mut repaints) = (std::time::Duration::ZERO, 0);
    for i in 0..=STEPS {
        if let Some(edit) = &data.edit {
            edit.scroll.set(48.0 * i as f32);
        }
        let start = std::time::Instant::now();
        let mut list = super::canvas::MeasuredCanvas::new(gfx);
        session.paint(&mut list, theme, scale, &Input::default(), &[], bounds, |ui| {
            view::panel(ui, data, PanelKind::Gallery);
        });
        let spec = super::gallery_view::scroll_spec(data, bounds, theme).ok_or("no gallery")?;
        let parts = split(&list.rec.ops, &spec).ok_or("no list in the picture")?;
        if let Some(old) = &last {
            repaints += u32::from(damage(old, &parts.content) != Damage::None);
            total += start.elapsed();
        } else {
            let (cw, ch) = (spec.viewport.w, spec.content_h);
            let painting = std::time::Instant::now();
            echo_gfx::render_raster(cw, ch, scale, None, |p| {
                let mut canvas = PainterCanvas::new(p).with_images(&data.images);
                super::canvas::replay(&parts.content, &mut canvas);
                canvas.error.map_or(Ok(()), Err)
            })
            .map_err(|e| e.to_string())?;
            println!(
                "list layer {cw:.0}x{ch:.0} DIP painted once: {:.2} ms",
                painting.elapsed().as_secs_f64() * 1000.0
            );
        }
        last = Some(parts.content);
    }
    let ms = total.as_secs_f64() * 1000.0 / f64::from(STEPS);
    println!("wheel step with layers: {ms:.2} ms, list repainted on {repaints} of {STEPS}, 0 ms per frame");
    Ok(())
}

/// The chat with document chips and a recognized-text chip waiting to be sent.
fn render_chat_docs(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    use super::chat::view::{sample, ChatData, ChatView, Msg as ChatMsg, HEIGHT, WIDTH};
    let theme = &super::chat::chat_theme(theme);
    let file = |name: &str| echo_core::chat::FileAttachment { name: name.into(), ..Default::default() };
    let mut messages = sample::messages();
    messages.truncate(2);
    if let Some(first) = messages.first_mut() {
        first.attachments = vec![file("report.pdf"), file("budget.xlsx")];
    }
    let attachments = [file("contract.docx"), file("ocr-1766750400000.txt"), file("screen-1766750400000.png")];
    let headers = sample::headers();
    let widgets = Default::default();
    let data = ChatData {
        messages: messages.iter().collect(),
        headers: &headers,
        current: "s0",
        revision: 1,
        streaming: false,
        can_continue: false,
        provider: "gemini",
        model: "gemini-flash-lite-latest".into(),
        attachments: &attachments,
        now: echo_core::chat::timestamp_key("2026-12-26T12:00:00Z").unwrap_or(0),
        zone_secs: 0,
        widgets: &widgets,
    };
    let mut view = ChatView::default();
    view.notice = format!("{} C:\\Users\\you\\Documents\\Echo\\Echo - report.docx", echo_core::i18n::tr("Saved:"));
    let bytes = echo_gfx::render_png(WIDTH, HEIGHT, scale, None, |p| {
        let mut canvas = PainterCanvas::new(p);
        view.prepare(&data, (WIDTH, HEIGHT), theme, &mut canvas);
        view.feed.scroll_to(0.0);
        view.prepare(&data, (WIDTH, HEIGHT), theme, &mut canvas);
        let mut session = Session::<ChatMsg>::new();
        let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
        session.paint(&mut canvas, theme, scale, &Input::default(), &[], bounds, |ui| {
            view.view(ui, &data);
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// What the chat render shows.
#[derive(Clone, Copy, PartialEq)]
enum ChatShot {
    Hub(bool),
    HubSudoku(echo_core::hub::Size),
    HubAllEdit,
    HubDrag(bool),
    HubEvening,
    HubSnow,
    HubRain,
    HubBottom,
    HubAll,
    HubAllBottom,
    HubEditBottom,
    HubPlayer(u8),
    Conversation,
    Widgets,
    News,
    Empty,
    /// An empty chat with no provider configured.
    NoAi,
    /// The ChatGPT plan, its limit used up.
    Plan,
    Attach,
    Suggest,
    History,
    /// A side drawer with this tab open.
    Drawer(&'static str),
    ModelMenu,
    /// Some models answered, the rest are being checked.
    ModelMenuPartial,
    /// The lightning dropdown: empty, or one of the states named here.
    Aliases(&'static str),
}

/// The chat window with a sample history; no files, no network.
/// `--render settings`: the panel inside the chat window.
pub fn render_chat_settings(path: &Path, theme: &Theme, scale: f32, page: SettingsPage) -> Result<(), String> {
    render_chat_window(path, theme, scale, ChatShot::Empty, Some(ChatPanel::Settings(Box::new(page))), None, None)
}

/// `--render recordings`: the panel inside a chat window of `size`.
pub fn render_chat_recordings(
    path: &Path,
    theme: &Theme,
    scale: f32,
    size: (f32, f32),
    page: super::recordings::RecordingsPage,
) -> Result<(), String> {
    let panel = ChatPanel::Recordings(Box::new(page));
    render_chat_window(path, theme, scale, ChatShot::Empty, Some(panel), Some(size), None)
}

/// What may take the feed's place.
enum ChatPanel {
    Settings(Box<SettingsPage>),
    Recordings(Box<super::recordings::RecordingsPage>),
}

fn sample_screenshot_thumbnail() -> echo_gfx::Image {
    let mut pixels = Vec::with_capacity(36 * 36 * 4);
    for y in 0..36u32 {
        for x in 0..36u32 {
            let bar = y >= 30;
            let card = (6..30).contains(&x) && (6..26).contains(&y);
            let title = (9..22).contains(&x) && (9..12).contains(&y);
            let line = (9..27).contains(&x) && ((15..17).contains(&y) || (19..21).contains(&y));
            let [r, g, b] = if bar {
                [26, 28, 34]
            } else if title {
                [96, 165, 250]
            } else if line {
                [140, 148, 165]
            } else if card {
                [38, 41, 49]
            } else {
                [24, 34, 58]
            };
            pixels.extend_from_slice(&[b, g, r, 255]);
        }
    }
    echo_gfx::Image::from_pbgra(36, 36, pixels)
}

fn render_chat_window(
    path: &Path,
    theme: &Theme,
    scale: f32,
    shot: ChatShot,
    panel: Option<ChatPanel>,
    size: Option<(f32, f32)>,
    model: Option<&str>,
) -> Result<(), String> {
    use super::alias_form_view::AliasesPanel;
    use super::chat::drawer::PanelTab;
    use super::chat::view::{sample, ChatData, ChatView, Msg as ChatMsg, HEIGHT, WIDTH};
    use echo_core::alias_form::FormMode;
    let theme = &super::chat::chat_theme(theme);
    let mut messages = sample::messages();
    let mut live = std::collections::HashMap::new();
    match shot {
        ChatShot::Widgets => {
            messages.clear();
            for (i, widget) in super::widgets::sample::all().into_iter().enumerate().take(2) {
                let id = format!("w{i}");
                messages.push(sample::widget_message(&id));
                live.insert(id, widget);
            }
        }
        ChatShot::News => {
            messages.clear();
            messages.push(sample::widget_message("news"));
            live.insert("news".into(), sample::news());
        }
        ChatShot::Drawer(tab) => {
            messages.clear();
            let side = PanelTab::from_id(tab).and_then(PanelTab::widget);
            if let Some((side, widget)) = side.zip(sample::panel(tab)) {
                live.insert(side.id().into(), widget);
            }
        }
        ChatShot::Conversation | ChatShot::Suggest | ChatShot::History => {
            let (list, widget) = sample::currency();
            messages = list;
            live.insert("w".into(), widget);
        }
        ChatShot::Plan => {
            messages.truncate(2);
            if let Some(m) = messages.last_mut() {
                (m.kind, m.answered_by) = ("error".into(), "chatgpt".into());
                m.content = super::chat::provider::failure("chatgpt", "subscription_sharing_usage_limit_exceeded");
                m.extra.insert(super::chat::conversation::PLAN_LIMIT_KEY.into(), true.into());
            }
        }
        ChatShot::Hub(_)
        | ChatShot::HubSudoku(_)
        | ChatShot::HubAllEdit
        | ChatShot::HubDrag(_)
        | ChatShot::HubEvening
        | ChatShot::HubRain
        | ChatShot::HubSnow
        | ChatShot::HubAll
        | ChatShot::HubAllBottom
        | ChatShot::HubBottom
        | ChatShot::HubEditBottom
        | ChatShot::HubPlayer(_)
        | ChatShot::Empty
        | ChatShot::NoAi
        | ChatShot::Attach
        | ChatShot::ModelMenu
        | ChatShot::ModelMenuPartial
        | ChatShot::Aliases(_) => messages.clear(),
    }
    let headers = sample::headers();
    let mut attachments = Vec::new();
    let mut images = std::collections::HashMap::new();
    let mut view = ChatView::default();
    if shot == ChatShot::Attach {
        let screen_path = "C:\\Users\\you\\AppData\\Local\\EchoAide\\captures\\screen-1766750400000.png";
        attachments.push(echo_core::chat::FileAttachment {
            name: "screen-1766750400000.png".into(),
            path: screen_path.into(),
            size: 248_576,
            mime_type: "image/png".into(),
        });
        attachments.push(echo_core::chat::FileAttachment {
            name: "quarterly-report.pdf".into(),
            path: "C:\\Users\\you\\Documents\\quarterly-report.pdf".into(),
            size: 184_320,
            mime_type: "application/pdf".into(),
        });
        let thumb_id = echo_ui::ImageId(1);
        images.insert(thumb_id, sample_screenshot_thumbnail());
        view.thumbnails.insert(screen_path.into(), thumb_id);
    }
    if matches!(shot, ChatShot::Empty | ChatShot::NoAi) {
        view.placeholder.advance();
    }
    if matches!(
        shot,
        ChatShot::Hub(_)
            | ChatShot::HubSudoku(_)
            | ChatShot::HubAllEdit
            | ChatShot::HubDrag(_)
            | ChatShot::HubEvening
            | ChatShot::HubRain
            | ChatShot::HubSnow
            | ChatShot::HubAll
            | ChatShot::HubAllBottom
            | ChatShot::HubBottom
            | ChatShot::HubEditBottom
            | ChatShot::HubPlayer(_)
    ) {
        super::chat::hub::sample(
            &mut view,
            &mut live,
            matches!(
                shot,
                ChatShot::Hub(true) | ChatShot::HubDrag(true) | ChatShot::HubEditBottom | ChatShot::HubAllEdit
            ),
        );
        if !matches!(shot, ChatShot::HubAll | ChatShot::HubAllBottom | ChatShot::HubAllEdit) {
            view.hub.cards = echo_core::hub::defaults();
        }
        if let ChatShot::HubPlayer(mode) = shot {
            view.hub.music = None;
            view.hub.external.remove("music");
            match mode {
                0 => {
                    super::chat::hub::sample_chooser(&mut view.hub, &mut images, false, false);
                    view.hub.player_picker.open = false;
                    let spotify = view.hub.player_picker.found.as_ref().unwrap()[0].clone();
                    view.hub.player_icon = view.hub.player_picker.icons.get(&spotify.target).copied();
                    view.hub.player = echo_core::hub::PlayerChoice::App(spotify);
                }
                1 => {
                    view.hub.player = echo_core::hub::PlayerChoice::Echo;
                }
                2 => {
                    super::chat::hub::sample_chooser(&mut view.hub, &mut images, false, false);
                }
                3 => {
                    super::chat::hub::sample_chooser(&mut view.hub, &mut images, true, false);
                }
                _ => {
                    super::chat::hub::sample_chooser(&mut view.hub, &mut images, false, true);
                }
            }
        }
        if let ChatShot::HubSudoku(size) = shot {
            view.hub.cards = vec![echo_core::hub::Card { id: "sudoku".into(), size }];
            view.sudoku = super::widgets::sudoku::sample();
            let cell = view.sudoku.grid.iter().position(|c| !c.fixed).unwrap_or(0);
            view.sudoku.grid[cell].value = view.sudoku.solution[cell];
        }
        if shot == ChatShot::HubEditBottom {
            view.hub.cards.retain(|c| !["map", "speedtest", "clipboard"].contains(&c.id.as_str()));
        }
        if matches!(shot, ChatShot::HubBottom | ChatShot::HubAllBottom | ChatShot::HubEditBottom) {
            view.hub.offset = f32::MAX;
        }
        if matches!(shot, ChatShot::HubSnow | ChatShot::HubRain) {
            if let Some(echo_core::widgets::Widget::Weather { state: echo_core::widgets::Load::Ready(w), .. }) =
                live.get_mut("hub:weather")
            {
                let code = if shot == ChatShot::HubRain { 61 } else { 75 };
                w.sky.code = Some(code);
                w.condition = echo_brain::feeds::weather::condition(
                    code,
                    if echo_core::i18n::language() == Language::Uk { "uk" } else { "en" },
                )
                .into();
                for h in &mut w.hourly {
                    h.code = if shot == ChatShot::HubRain { 61 } else { 75 };
                }
            }
        }
    }
    let data = ChatData {
        messages: messages.iter().collect(),
        headers: &headers,
        current: "s0",
        revision: 1,
        streaming: false,
        can_continue: false,
        provider: match shot {
            ChatShot::NoAi => "",
            ChatShot::Plan => "chatgpt",
            _ => "gemini",
        },
        model: if shot == ChatShot::NoAi { String::new() } else { model.unwrap_or("gemini-3.5-flash-lite").into() },
        attachments: &attachments,
        now: echo_core::chat::timestamp_key(if shot == ChatShot::HubEvening {
            "2026-12-26T19:15:00Z"
        } else {
            "2026-12-26T12:00:00Z"
        })
        .unwrap_or(0),
        zone_secs: 0,
        widgets: &live,
    };
    view.history_open = shot == ChatShot::History;
    if shot == ChatShot::History {
        // The search typed: the chats whose title holds the word.
        let word = if echo_core::i18n::language() == echo_core::i18n::Language::Uk { "план" } else { "plan" };
        view.history_search.insert(word);
        let ids = headers.iter().filter(|h| h.title.to_lowercase().contains(word)).map(|h| h.id.clone()).collect();
        view.history_found = Some((word.into(), ids));
    }
    match panel {
        Some(ChatPanel::Settings(page)) => {
            images.extend(page.player_images());
            view.settings = Some(page);
        }
        Some(ChatPanel::Recordings(page)) => view.recordings_page = Some(page),
        None => {}
    }
    // Tall enough for the whole conversation.
    let tall = if shot == ChatShot::Conversation { 1060.0 } else { HEIGHT };
    let (width, height) = size.unwrap_or((WIDTH, tall));
    if let ChatShot::Drawer(tab) = shot {
        let settings = echo_core::settings::Settings { default_city: city().into(), ..Default::default() };
        view.panel.configure(&settings);
        view.panel.today = "2026-12-26".into();
        view.side = PanelTab::from_id(tab);
        if tab == "screen-shot" {
            use super::chat::screen_tab;
            let id = echo_ui::ImageId(2);
            view.side = PanelTab::from_id("screen");
            view.panel.screen = screen_tab::sample_state(id);
            if let Some(shot) = &view.panel.screen.shot {
                let (w, h, pixels) = &shot.preview;
                images.insert(id, echo_gfx::Image::from_pbgra(*w, *h, pixels.clone()));
            }
        }
        view.side_left = matches!(tab, "calculator" | "map" | "sudoku");
        view.focus_field = tab == "calculator";
        if tab == "sudoku" {
            view.sudoku = super::widgets::sudoku::sample();
        } else if tab == "map" {
            let (ids, imgs) = super::widgets::map::fake_tiles(&view.map.core, WIDTH - 60.0, HEIGHT - 180.0);
            view.tile_ids = ids;
            images.extend(imgs);
        }
    }
    view.models_open = matches!(shot, ChatShot::ModelMenu | ChatShot::ModelMenuPartial);
    if view.models_open {
        view.models.checking = true;
    }
    if shot == ChatShot::ModelMenuPartial {
        view.models.spin = 120.0;
        let answered = ["gemini-flash-lite-latest", "gemini-2.5-flash-lite", "gemini-2.5-flash"];
        view.models.list = Some(Ok(answered.map(String::from).into()));
    }
    // Where the pointer rests in the dropdown's hover pictures (window DIPs).
    let mut pointer = None;
    if let ChatShot::Aliases(state) = shot {
        let mut quick = AliasesPanel::new(FormMode::Alias);
        quick.open_list();
        if matches!(state, "list" | "confirm" | "menu") {
            let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
            let step = echo_core::workflows::WorkflowStep {
                kind: echo_core::workflows::StepType::App,
                target: "code".into(),
                ..Default::default()
            };
            let alias = |id: &str, name: &str, tag: &str, description: &str| echo_core::workflows::WorkflowAlias {
                id: id.into(),
                name: name.into(),
                alias: tag.into(),
                description: description.into(),
                steps: vec![step.clone(), step.clone()],
                ..Default::default()
            };
            quick.set_workflows(vec![
                alias("a", if uk { "Робочий режим" } else { "Work mode" }, "work", ""),
                alias(
                    "b",
                    if uk { "Перерва" } else { "Break time" },
                    "break",
                    if uk { "Пауза й нагадування" } else { "Pause and a reminder" },
                ),
            ]);
            if state == "confirm" {
                quick.view = super::alias_form_view::PanelView::ConfirmDelete(1);
            } else if state == "menu" {
                quick.open_row_menu(0, echo_ui::Point::new(150.0, 70.0));
            } else {
                pointer = Some(echo_ui::Point::new(700.0, 135.0));
            }
        } else if state == "hover" {
            pointer = Some(echo_ui::Point::new(748.0, 373.0));
        } else if state == "tooltip" {
            pointer = Some(echo_ui::Point::new(858.0, 40.0));
        }
        if matches!(state, "form" | "errors" | "advanced") {
            quick = super::alias_form_view::sample_panel(FormMode::Alias);
            if state == "advanced" {
                quick.open_new();
                if let super::alias_form_view::PanelView::Form(form) = &mut quick.view {
                    form.advanced_open = true;
                }
            }
            if state == "errors" {
                quick.open_new();
                if let super::alias_form_view::PanelView::Form(form) = &mut quick.view {
                    form.validate(&[], &[], echo_core::i18n::language());
                }
            }
        }
        view.quick = Some(quick);
    }
    if shot == ChatShot::Suggest {
        let query = "1+23+4-5";
        view.editor = echo_ui::EditorState::from_text(query);
        let lang = if echo_core::i18n::language() == echo_core::i18n::Language::Uk { "uk" } else { "en" };
        let rows = echo_core::spotlight::search(query, &[], &[], lang);
        view.suggestions = echo_core::chat::suggest::sections(query, rows);
    }
    let bytes = echo_gfx::render_png(width, height, scale, None, |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&images);
        view.prepare(&data, (width, height), theme, &mut canvas);
        // Show the conversation from its start.
        view.feed.scroll_to(0.0);
        view.prepare(&data, (width, height), theme, &mut canvas);
        let mut session = Session::<ChatMsg>::new();
        let bounds = Rect::new(0.0, 0.0, width, height);
        let rest = Input::default().with_pointer(pointer);
        // Two passes: the field takes the focus it asked for, so the caret shows. A tooltip
        // needs the pointer to have rested for its delay, hence the second time stamp.
        let mut widths = Widths::new();
        for time in [0, echo_ui::TOOLTIP_DELAY_MS] {
            let input = rest.clone().at_time(time);
            let events = session.step(&input);
            let mut unused = MeasureCanvas { record: RecordingCanvas::new(), dwrite: p.dwrite(), widths: &mut widths };
            session.paint(&mut unused, theme, scale, &input, &events, bounds, |ui| {
                view.view(ui, &data);
            });
        }
        let _ = session.step(&rest.clone().at_time(2 * echo_ui::TOOLTIP_DELAY_MS));
        if let Some(page) = &mut view.recordings_page {
            page.relayout();
        }
        let rest = if matches!(shot, ChatShot::HubDrag(_)) {
            let tile = |action: ChatMsg| {
                session.frame().hits.iter().find(|hit| hit.action == Some(action.clone())).map(|hit| hit.rect)
            };
            if let (Some(from), Some(to)) = (tile(ChatMsg::HubOpen("calendar")), tile(ChatMsg::OpenWidget("projects")))
            {
                let origin = echo_ui::Point::new(from.x + 130.0, from.y + 45.0);
                let pointer = echo_ui::Point::new(to.right() - 25.0, to.y + 64.0);
                for input in
                    [Input::at(origin).press(echo_ui::Button::Left), Input::at(pointer).hold(echo_ui::Button::Left)]
                {
                    let mut measured =
                        MeasureCanvas { record: RecordingCanvas::new(), dwrite: p.dwrite(), widths: &mut widths };
                    session.run(&mut measured, theme, scale, &input, bounds, |ui| {
                        view.view(ui, &data);
                    });
                }
                Input::at(pointer).hold(echo_ui::Button::Left)
            } else {
                rest
            }
        } else {
            rest
        };
        let mut recorded = MeasureCanvas { record: RecordingCanvas::new(), dwrite: p.dwrite(), widths: &mut widths };
        session.paint(&mut recorded, theme, scale, &rest, &[], bounds, |ui| {
            view.view(ui, &data);
        });
        super::canvas::replay(&super::chat::measure::visible_ops(recorded.record.ops), &mut canvas);
        if let (Some((_, text)), Some(at)) = (session.tooltip.visible(), pointer) {
            super::chat::view::paint_tooltip(&mut canvas, theme, at, (width, height), text);
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn weather_faces(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    data.layout.entries.retain(|e| e.id == "weather");
    let bg = theme.bar_bg;
    let strips = [
        (Rect::new(12.0, 12.0, 640.0, 40.0), false),
        (Rect::new(12.0, 68.0, 260.0, 40.0), false),
        (Rect::new(12.0, 124.0, 260.0, 72.0), false),
        (Rect::new(12.0, 212.0, 40.0, 240.0), true),
    ];
    let bytes = echo_gfx::render_png(664.0, 464.0, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p);
        for (r, vertical) in strips {
            Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], r, |ui| {
                view::bar(ui, &data, vertical, 0.0, 0.0);
            });
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn downloads_faces(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    super::bar_tools::sample(&mut data);
    data.layout.entries = vec![echo_core::settings::BarEntry {
        id: "downloads".into(),
        r#type: "widget".into(),
        at: Some(0.0),
        ..Default::default()
    }];
    let bg = theme.bar_bg;
    let strips = [
        (Rect::new(12.0, 12.0, 740.0, 44.0), false),
        (Rect::new(12.0, 68.0, 260.0, 44.0), false),
        (Rect::new(12.0, 124.0, 44.0, 180.0), true),
    ];
    let bytes = echo_gfx::render_png(764.0, 320.0, scale, Some(echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0)), |p| {
        let mut canvas = PainterCanvas::new(p);
        for (r, vertical) in strips {
            Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], r, |ui| {
                view::bar(ui, &data, vertical, 0.0, 0.0);
            });
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
