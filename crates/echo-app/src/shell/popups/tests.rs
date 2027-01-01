use echo_ui::{Input, RecordingCanvas, Session, Theme};

use echo_core::widgets::password::{PassMode, PassPreset};

use crate::shell::bar_tools::ToolMsg;

use super::*;

fn frame(data: &BarData, kind: PanelKind) -> echo_ui::Frame<Msg> {
    let (w, h) = size(kind, data).expect("a popup kind");
    let mut session = Session::new();
    let mut canvas = RecordingCanvas::new();
    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
    session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
        super::super::view::panel(ui, data, kind);
    });
    session.frame().clone()
}

fn actions(data: &BarData, kind: PanelKind) -> Vec<Msg> {
    frame(data, kind).hits.into_iter().filter_map(|h| h.action).collect()
}

#[test]
fn custom_minutes_accept_a_comma_and_reject_nonsense() {
    assert_eq!(custom_secs(" 2,5 "), Some(150));
    assert_eq!(custom_secs("1440"), Some(86_400));
    for bad in ["", "0", "-1", "1441", "NaN", "inf", "ten"] {
        assert_eq!(custom_secs(bad), None, "{bad}");
    }
}

#[test]
fn enter_starts_the_typed_timer_once() {
    let (mut popups, mut data) = (Popups::default(), BarData::default());
    popups.opened(PanelKind::Timer, &mut data);
    for ch in "12".chars() {
        popups.typed(PanelKind::Timer, ch, &mut data);
    }
    let enter = (Key::Enter, false, false);
    let sent = popups.key(PanelKind::Timer, enter, None, &mut data);
    assert_eq!(sent, KeyOutcome::Send(Msg::Action(ActionMsg::CustomTimer(720))));
    assert_eq!(popups.key(PanelKind::Timer, enter, None, &mut data), KeyOutcome::Panel);
}

#[test]
fn every_popup_offers_its_controls() {
    let mut data = BarData::default();
    let mut popups = Popups::default();
    popups.opened(PanelKind::Password, &mut data);
    assert_eq!(data.password.current.len(), 16);
    let password = actions(&data, PanelKind::Password);
    for msg in [PasswordMsg::Close, PasswordMsg::Refresh, PasswordMsg::Copy, PasswordMsg::Preset(PassPreset::Pin)] {
        assert!(password.contains(&Msg::PasswordPopup(msg.clone())), "{msg:?}");
    }
    assert!(actions(&data, PanelKind::Timer).contains(&Msg::Action(ActionMsg::PomodoroSkip)));
    assert!(actions(&data, PanelKind::Calendar).contains(&Msg::Calendar(CalendarMsg::Shift(1))));
}

#[test]
fn an_empty_project_list_opens_the_folder_editor_not_settings() {
    let mut data = BarData::default();
    data.tools.card.loaded = true;
    let offered = actions(&data, PanelKind::Projects);
    assert!(!offered.contains(&Msg::OpenSettings));
    let editor = Msg::Tool(ToolMsg::RootsToggle);
    assert_eq!(offered.iter().filter(|m| **m == editor).count(), 2, "the toolbar's and the list's");
}

#[test]
fn password_messages_change_the_result() {
    let (mut popups, mut data) = (Popups::default(), BarData::default());
    popups.opened(PanelKind::Password, &mut data);
    popups.password(PasswordMsg::Preset(PassPreset::Pin), &mut data);
    assert_eq!(data.password.current.len(), 6);
    popups.password(PasswordMsg::Slide(1000), &mut data);
    assert_eq!(data.password.current.len(), 64);
    let grown = size(PanelKind::Password, &data);
    popups.password(PasswordMsg::Mode(PassMode::Passphrase), &mut data);
    assert_ne!(size(PanelKind::Password, &data), grown);
    assert!(data.password.current.contains('-'));
    assert!(slider_msg(tr("Word count:"), 0.5).is_some() && slider_msg("Volume", 0.5).is_none());
}

#[test]
fn password_popup_keeps_its_size_and_remembers_history_across_reopen() {
    let (mut popups, mut data) = (Popups::default(), BarData::default());
    popups.opened(PanelKind::Password, &mut data);
    let initial_size = size(PanelKind::Password, &data);
    let any_copy_history = |data: &BarData| {
        actions(data, PanelKind::Password).iter().any(|m| matches!(m, Msg::PasswordPopup(PasswordMsg::CopyHistory(_))))
    };
    assert!(!any_copy_history(&data));

    for _ in 0..6 {
        popups.password(PasswordMsg::Refresh, &mut data);
        assert_eq!(size(PanelKind::Password, &data), initial_size);
    }

    let previous = data.password.current.clone();
    popups.opened(PanelKind::Password, &mut data);
    assert_eq!(size(PanelKind::Password, &data), initial_size);
    assert_eq!(data.password.history.get(1), Some(&previous));
    assert!(actions(&data, PanelKind::Password).contains(&Msg::PasswordPopup(PasswordMsg::CopyHistory(1))));
}

#[test]
fn calendar_moves_from_today_and_reopens_on_it() {
    let (mut popups, mut data) = (Popups::default(), BarData::default());
    data.system.date = (2026, 12, 26, 6);
    data.calendar.shift(1, data.system.date);
    assert_eq!(data.calendar.resolved(data.system.date), (2027, 1));
    popups.opened(PanelKind::Calendar, &mut data);
    assert_eq!(data.calendar.resolved(data.system.date), (2026, 12));
}

#[test]
fn calendar_connect_form_handles_enter_paste_and_escape_order() {
    let (mut popups, mut data) = (Popups::default(), BarData::default());
    data.system.date = (2026, 12, 30, 3);
    data.calendar.open_connect();
    assert_eq!(popups.key(PanelKind::Calendar, (Key::Enter, false, false), None, &mut data), KeyOutcome::Panel);
    let paste = Some("https://calendar.google.com/calendar/ical/secret/basic.ics\n");
    assert_eq!(popups.key(PanelKind::Calendar, (Key::Char('V'), false, true), paste, &mut data), KeyOutcome::Handled);
    assert_eq!(data.calendar.form_input.text(), "https://calendar.google.com/calendar/ical/secret/basic.ics");
    assert_eq!(
        popups.key(PanelKind::Calendar, (Key::Enter, false, false), None, &mut data),
        KeyOutcome::Send(Msg::Calendar(CalendarMsg::Submit))
    );
    assert!(popups.escape(PanelKind::Calendar, &mut data));
    assert!(!popups.escape(PanelKind::Calendar, &mut data));
}

#[test]
fn calendar_add_button_only_when_connected_and_new_event_tabs_fields_and_uia() {
    use echo_ui::{Event, KeyPress, Role};

    let (mut popups, mut data) = (Popups::default(), BarData::default());
    data.system.date = (2026, 12, 30, 3);
    data.clock = "14:32".into();

    assert!(!actions(&data, PanelKind::Calendar).contains(&Msg::Calendar(CalendarMsg::OpenNewEvent)));

    data.calendar.set_sample("Work", Vec::new(), data.system.date);
    assert!(actions(&data, PanelKind::Calendar).contains(&Msg::Calendar(CalendarMsg::OpenNewEvent)));

    data.calendar.open_new_event(data.system.date, &data.clock);
    let (w, h) = size(PanelKind::Calendar, &data).unwrap();
    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
    let mut session = Session::new();
    let paint_mut = |session: &mut Session<Msg>, data: &mut BarData, input: &Input, events: &[Event<Msg>]| {
        let mut again = false;
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, input, events, bounds, |ui| {
            again = calendar_panel_mut(ui, data, ui.remaining());
        });
        if again {
            let follow = session.step(&Input::default());
            let mut canvas2 = RecordingCanvas::new();
            session.paint(&mut canvas2, &Theme::dark(), 1.0, &Input::default(), &follow, bounds, |ui| {
                let _ = calendar_panel_mut(ui, data, ui.remaining());
            });
        }
    };

    paint_mut(&mut session, &mut data, &Input::default(), &[]);
    assert_eq!(data.calendar.new_event.focused, Some(calendar::NewField::Title));

    let edits: Vec<_> = session.frame().a11y_nodes.iter().filter(|n| n.role == Role::Edit).cloned().collect();
    assert_eq!(edits.len(), 3);
    assert!(edits.iter().all(|e| !e.password && e.value.is_some()));
    let tree = super::super::uia_surfaces::bar_tree(
        &data,
        None,
        Some((&session, Default::default(), PanelKind::Calendar)),
        None,
        true,
        (w as f32, h as f32),
    );
    assert!(tree.nodes.iter().any(|n| n.role == Role::Edit && n.name == "Title" && !n.password));

    for ch in "Meet".chars() {
        popups.typed(PanelKind::Calendar, ch, &mut data);
    }
    assert_eq!(
        popups.key(PanelKind::Calendar, (Key::Char('V'), false, true), Some("ing\n"), &mut data),
        KeyOutcome::Handled
    );
    assert_eq!(data.calendar.new_event.title.text(), "Meeting");
    assert_eq!(
        popups.key(PanelKind::Calendar, (Key::Enter, false, false), None, &mut data),
        KeyOutcome::Send(Msg::Calendar(CalendarMsg::SubmitNewEvent))
    );

    let tab = Input::default().with_key(KeyPress::plain(Key::Tab));
    let ev = session.step(&tab);
    paint_mut(&mut session, &mut data, &tab, &ev);
    assert_eq!(data.calendar.new_event.focused, None);
    assert_eq!(popups.key(PanelKind::Calendar, (Key::Space, false, false), None, &mut data), KeyOutcome::Panel);

    let ev = session.step(&tab);
    paint_mut(&mut session, &mut data, &tab, &ev);
    assert_eq!(data.calendar.new_event.focused, Some(calendar::NewField::Start));

    let ev = session.step(&tab);
    paint_mut(&mut session, &mut data, &tab, &ev);
    assert_eq!(data.calendar.new_event.focused, Some(calendar::NewField::End));

    let back_tab = Input::default().with_key(KeyPress::shift(Key::Tab));
    let ev = session.step(&back_tab);
    paint_mut(&mut session, &mut data, &back_tab, &ev);
    assert_eq!(data.calendar.new_event.focused, Some(calendar::NewField::Start));

    data.calendar.toggle_all_day();
    paint_mut(&mut session, &mut data, &Input::default(), &[]);
    let edits_all_day: Vec<_> = session.frame().a11y_nodes.iter().filter(|n| n.role == Role::Edit).collect();
    assert_eq!(edits_all_day.len(), 1);

    assert!(!popups.escape(PanelKind::Calendar, &mut data));
    assert_eq!(data.calendar.pane, calendar::Pane::NewEvent);
    assert_eq!(data.calendar.new_event.title.text(), "Meeting");
}

#[test]
fn calendar_new_event_draft_survives_close_and_reopen_across_midnight() {
    use echo_core::ics::Date;
    use echo_ui::{Event, Role};

    let (mut popups, mut data) = (Popups::default(), BarData::default());
    data.system.date = (2026, 12, 30, 3);
    data.clock = "14:32".into();
    data.calendar.set_sample("Work", Vec::new(), data.system.date);
    data.calendar.open_new_event(data.system.date, &data.clock);

    for ch in "Flight check".chars() {
        popups.typed(PanelKind::Calendar, ch, &mut data);
    }
    data.calendar.new_event.focused = Some(calendar::NewField::Start);
    data.calendar.new_event.start = echo_core::textbox::TextBox::from_text("16:15");
    data.calendar.on_new_event_field_changed(calendar::NewField::Start);
    data.calendar.new_event.focused = Some(calendar::NewField::End);
    data.calendar.new_event.end = echo_core::textbox::TextBox::from_text("19:45");
    data.calendar.on_new_event_field_changed(calendar::NewField::End);
    data.calendar.new_event.focused = Some(calendar::NewField::Title);
    data.calendar.toggle_all_day();
    assert!(data.calendar.new_event.all_day);
    assert!(data.calendar.new_event.end_edited);
    assert!(!popups.escape(PanelKind::Calendar, &mut data));
    assert_eq!(data.calendar.pane, calendar::Pane::NewEvent);

    data.calendar.shift(1, data.system.date);
    assert_eq!(data.calendar.resolved(data.system.date), (2027, 1));
    assert_eq!(data.calendar.resolved_selected(data.system.date), Date::new(2026, 12, 30));

    data.calendar.select_day(Date::new(2027, 1, 15), data.system.date);
    assert_eq!(data.calendar.resolved_selected(data.system.date), Date::new(2027, 1, 15));

    data.system.date = (2027, 1, 1, 5);
    data.clock = "00:10".into();
    popups.opened(PanelKind::Calendar, &mut data);

    assert_eq!(data.calendar.pane, calendar::Pane::NewEvent);
    assert_eq!(data.calendar.resolved(data.system.date), (2027, 1));
    assert_eq!(data.calendar.resolved_selected(data.system.date), Date::new(2027, 1, 15));
    assert_eq!(data.calendar.new_event.title.text(), "Flight check");
    assert_eq!(data.calendar.new_event.start.text(), "16:15");
    assert_eq!(data.calendar.new_event.end.text(), "19:45");
    assert!(data.calendar.new_event.all_day);
    assert!(data.calendar.new_event.end_edited);

    let paint_with_focus = |data: &mut BarData| {
        let (w, h) = size(PanelKind::Calendar, data).unwrap();
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut session = Session::new();
        let mut again = false;
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            again = calendar_panel_mut(ui, data, ui.remaining());
        });
        if again {
            let follow: Vec<Event<Msg>> = session.step(&Input::default());
            let mut canvas2 = RecordingCanvas::new();
            session.paint(&mut canvas2, &Theme::dark(), 1.0, &Input::default(), &follow, bounds, |ui| {
                let _ = calendar_panel_mut(ui, data, ui.remaining());
            });
        }
        session
    };

    let session = paint_with_focus(&mut data);
    assert_eq!(data.calendar.new_event.focused, Some(calendar::NewField::Title));
    assert_eq!(session.frame().a11y_nodes.iter().filter(|n| n.role == Role::Edit).count(), 1);

    data.calendar.toggle_all_day();
    data.calendar.new_event.start = echo_core::textbox::TextBox::from_text("17:00");
    data.calendar.on_new_event_field_changed(calendar::NewField::Start);
    assert_eq!(data.calendar.new_event.end.text(), "19:45");

    let mut data2 = BarData::default();
    data2.system.date = (2026, 12, 30, 3);
    data2.clock = "23:55".into();
    data2.calendar.set_sample("Work", Vec::new(), data2.system.date);
    data2.calendar.open_new_event(data2.system.date, &data2.clock);
    data2.calendar.new_event.focused = Some(calendar::NewField::Start);
    data2.system.date = (2027, 1, 1, 5);
    popups.opened(PanelKind::Calendar, &mut data2);
    assert_eq!(data2.calendar.resolved(data2.system.date), (2026, 12));
    assert_eq!(data2.calendar.resolved_selected(data2.system.date), Date::new(2026, 12, 30));
    let _ = paint_with_focus(&mut data2);
    assert_eq!(data2.calendar.new_event.focused, Some(calendar::NewField::Start));
}

#[test]
fn calendar_cancel_button_and_disconnect_clear_new_event_draft() {
    use echo_ui::Role;

    let (mut popups, mut data) = (Popups::default(), BarData::default());
    data.system.date = (2026, 12, 30, 3);
    data.clock = "14:32".into();
    data.calendar.set_sample("Work", Vec::new(), data.system.date);
    data.calendar.open_new_event(data.system.date, &data.clock);
    data.calendar.new_event.title = echo_core::textbox::TextBox::from_text("Draft");
    data.calendar.toggle_all_day();

    let f = frame(&data, PanelKind::Calendar);
    let cancel_hit = f.hits.iter().find(|h| h.action == Some(Msg::Calendar(CalendarMsg::Back))).expect("cancel button");
    assert_eq!(cancel_hit.name, "Cancel");
    assert_eq!(cancel_hit.tooltip.as_deref(), Some("Cancel"));
    assert!(!f.hits.iter().any(|h| h.name == "Back"));
    let (w, h) = size(PanelKind::Calendar, &data).unwrap();
    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
    let mut session = Session::new();
    let mut canvas = RecordingCanvas::new();
    session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
        calendar_panel(ui, &data, ui.remaining());
    });
    let tree = super::super::uia_surfaces::bar_tree(
        &data,
        None,
        Some((&session, Default::default(), PanelKind::Calendar)),
        None,
        true,
        (w as f32, h as f32),
    );
    assert!(tree.nodes.iter().any(|n| n.role == Role::Button && n.name == "Cancel"));

    data.calendar.back();
    assert_eq!(data.calendar.pane, calendar::Pane::Agenda);
    assert!(data.calendar.new_event.title.text().is_empty());
    assert!(!data.calendar.new_event.all_day);

    data.calendar.open_new_event(data.system.date, &data.clock);
    data.calendar.new_event.title = echo_core::textbox::TextBox::from_text("Before disconnect");
    data.calendar.toggle_all_day();
    let _ = data.calendar.disconnect();
    assert_eq!(data.calendar.pane, calendar::Pane::Agenda);
    assert!(data.calendar.new_event.title.text().is_empty());
    assert!(!data.calendar.new_event.all_day);
    assert!(!data.calendar.connected);
    popups.opened(PanelKind::Calendar, &mut data);
    assert_eq!(data.calendar.pane, calendar::Pane::Agenda);
}

#[test]
fn calendar_pending_row_shows_waiting_and_dismiss_button() {
    let mut data = BarData::default();
    data.system.date = (2026, 12, 30, 3);
    data.calendar.set_sample("Work", Vec::new(), data.system.date);
    let lt = |h: u16, m: u16| echo_core::ics::LocalTime {
        date: echo_core::ics::Date::new(2026, 12, 30),
        minute: h * 60 + m,
    };
    data.calendar.add_sample_pending("Team sync", lt(16, 0), lt(17, 0), false);
    let id = data.calendar.pending[0].id;

    let f = frame(&data, PanelKind::Calendar);
    assert!(f.a11y_nodes.iter().any(|n| n.role == Role::ListItem && n.name.contains("Waiting for the calendar")));
    assert!(f.hits.iter().any(|h| h.action == Some(Msg::Calendar(CalendarMsg::DismissPending(id)))));
}

#[test]
fn bar_buttons_have_tooltips_and_light_up_while_their_popup_is_open() {
    let mut data = super::super::render::sample_data();
    data.layout.entries = ["filesearch", "password", "tray", "clock", "cpu"]
        .map(|id| echo_core::settings::BarEntry { id: id.into(), r#type: "widget".into(), ..Default::default() })
        .into();
    let paint = |data: &BarData| {
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, 900.0, 64.0),
            |ui| {
                super::super::view::bar(ui, data, false, 0.0, 0.0);
            },
        );
        (session.frame().clone(), canvas.ops)
    };
    let (frame, closed) = paint(&data);
    let tips: Vec<_> = frame.hits.iter().filter_map(|h| h.tooltip.as_deref()).collect();
    for tip in ["Search", "Password Generator", "Tray apps", "Calendar"] {
        assert!(tips.contains(&tip), "{tip} in {tips:?}");
    }
    // A widget that is not clickable has one too.
    assert!(tips.iter().any(|t| t.starts_with("CPU usage")), "{tips:?}");
    for kind in [PanelKind::Password, PanelKind::Tray] {
        data.actions.open = Some(kind);
        assert_ne!(paint(&data).1, closed, "{kind:?}");
    }
    data.actions.open = Some(PanelKind::Calendar);
    assert_eq!(paint(&data).1, closed);
}

#[test]
fn battery_popup_fits_content_and_exposes_settings_button() {
    let mut data = BarData::default();
    data.system.battery = Some(62);
    data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 62, 0, 8100));
    let normal_size = size(PanelKind::Battery, &data).unwrap();
    assert_eq!(normal_size.0, 220);
    assert!(normal_size.1 < 200, "size={normal_size:?}");
    assert!(actions(&data, PanelKind::Battery).contains(&Msg::OpenPowerSettings));

    data.system.battery_state = Some(echo_core::battery::from_power_status(0, 4, 4, 1, 300));
    data.system.battery = Some(4);
    let critical_size = size(PanelKind::Battery, &data).unwrap();
    assert!(critical_size.1 > normal_size.1);
    let f = frame(&data, PanelKind::Battery);
    assert!(f.a11y_nodes.iter().any(|n| n.name == tr("Critically low battery")));

    data.system.battery = None;
    data.system.battery_state = Some(echo_core::battery::from_power_status(1, 128, 255, 0, u32::MAX));
    let desktop_size = size(PanelKind::Battery, &data).unwrap();
    assert!(desktop_size.1 < normal_size.1);
    assert!(actions(&data, PanelKind::Battery).contains(&Msg::OpenPowerSettings));
}

#[test]
fn battery_chip_renders_low_saver_and_desktop_states() {
    let paint_chip = |data: &BarData, variant: &str| {
        let mut d = BarData { system: data.system.clone(), ..BarData::default() };
        d.layout.entries = vec![echo_core::settings::BarEntry {
            id: "battery".into(),
            r#type: "widget".into(),
            variant: variant.into(),
            ..Default::default()
        }];
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, 1200.0, 44.0),
            |ui| {
                super::super::view::bar(ui, &d, false, 0.0, 0.0);
            },
        );
        (session.frame().clone(), canvas.ops)
    };

    let mut data = BarData::default();
    data.system.battery = Some(62);
    data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 62, 0, 8100));
    let (chip_f, chip_ops) = paint_chip(&data, "chip");
    let (_, details_ops) = paint_chip(&data, "details");
    assert_ne!(chip_ops, details_ops);
    assert!(chip_f.hits.iter().any(|h| h.action == Some(Msg::Open(PanelKind::Battery))));

    data.system.battery_state = Some(echo_core::battery::from_power_status(0, 4, 14, 0, 1200));
    data.system.battery = Some(14);
    let (_, low_ops) = paint_chip(&data, "chip");
    assert_ne!(chip_ops, low_ops);

    data.system.battery = None;
    data.system.battery_state = Some(echo_core::battery::from_power_status(1, 128, 255, 0, u32::MAX));
    let (desktop_f, _) = paint_chip(&data, "chip");
    assert!(desktop_f.hits.iter().any(|h| h.action == Some(Msg::Open(PanelKind::Battery))));
}

#[test]
fn ipcalc_fits_720p_and_hides_subnetting_for_32_and_one_page_pager() {
    let mut data = BarData::default();
    let default_size = size(PanelKind::IpCalc, &data).unwrap();
    assert_eq!(default_size.0, 560);
    assert!(default_size.1 <= 640, "default_size={default_size:?}");
    let one_page_hits = frame(&data, PanelKind::IpCalc).hits;
    assert!(!one_page_hits.iter().any(|h| h.name == tr("First page")));

    data.tools.ip.apply_preset("10.0.0.1", 16);
    data.tools.ip.set_split_prefix(26);
    let paged_size = size(PanelKind::IpCalc, &data).unwrap();
    assert_eq!(paged_size.0, 560);
    assert!(paged_size.1 <= 640, "paged_size={paged_size:?}");
    let paged_hits = frame(&data, PanelKind::IpCalc).hits;
    assert!(paged_hits.iter().any(|h| h.name == tr("First page")));
    assert!(paged_hits.iter().any(|h| h.action == Some(Msg::Tool(ToolMsg::IpSetPage(21)))));

    data.tools.ip.set_cidr(32);
    let slash32_size = size(PanelKind::IpCalc, &data).unwrap();
    assert!(slash32_size.1 < 600);
    assert!(!frame(&data, PanelKind::IpCalc).hits.iter().any(|h| h.name == tr("Subnet prefix:")));

    data.tools.ip.set_input("not-an-ip");
    let invalid_size = size(PanelKind::IpCalc, &data).unwrap();
    assert!(invalid_size.1 < 400);
    assert!(!frame(&data, PanelKind::IpCalc)
        .hits
        .iter()
        .any(|h| matches!(h.action, Some(Msg::Tool(ToolMsg::IpCopy { .. })))));
}

#[test]
fn ipcalc_escape_closes_dropdown_first_then_popup() {
    let (mut popups, mut data) = (Popups::default(), BarData::default());
    assert!(!popups.escape(PanelKind::IpCalc, &mut data));

    data.tools.ip_ui.prefix_select.open_at(23);
    assert!(popups.escape(PanelKind::IpCalc, &mut data));
    assert!(!data.tools.ip_ui.prefix_select.open);
    assert!(!popups.escape(PanelKind::IpCalc, &mut data));

    data.tools.ip_ui.split_select.open_at(0);
    assert!(popups.escape(PanelKind::IpCalc, &mut data));
    assert!(!data.tools.ip_ui.split_select.open);
    assert!(!popups.escape(PanelKind::IpCalc, &mut data));
}

#[test]
fn ipcalc_slider_arrows_copy_keys_and_reopen_reset() {
    use echo_ui::{KeyPress, Role};

    let mut data = BarData::default();
    let (w, h) = size(PanelKind::IpCalc, &data).unwrap();
    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
    let mut session = Session::new();
    let mut canvas = RecordingCanvas::new();
    session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
        super::super::view::panel_mut(ui, &mut data, PanelKind::IpCalc);
    });
    let copy_actions: Vec<_> = session
        .frame()
        .hits
        .iter()
        .filter_map(|hit| match &hit.action {
            Some(Msg::Tool(ToolMsg::IpCopy { key, .. })) => Some(*key),
            _ => None,
        })
        .collect();
    assert_eq!(copy_actions, vec!["net", "bcast", "range", "mask", "wildcard"]);

    let slider_id = session.frame().hits.iter().find(|hit| hit.role == Role::Slider).unwrap().id;
    session.focus(slider_id);
    let input = Input::default().with_key(KeyPress::plain(Key::Right));
    let events = session.step(&input);
    let mut canvas2 = RecordingCanvas::new();
    session.paint(&mut canvas2, &Theme::dark(), 1.0, &input, &events, bounds, |ui| {
        super::super::view::panel_mut(ui, &mut data, PanelKind::IpCalc);
    });
    assert_eq!(data.tools.ip.cidr, 25);
    assert_eq!(data.tools.ip.input.text(), "192.168.1.1");

    data.tools.ip.mark_copied(Some("net"));
    let mut canvas_copied = RecordingCanvas::new();
    session.paint(&mut canvas_copied, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
        super::super::view::panel_mut(ui, &mut data, PanelKind::IpCalc);
    });
    assert_ne!(canvas2.ops, canvas_copied.ops);

    let mut popups = Popups::default();
    popups.opened(PanelKind::IpCalc, &mut data);
    assert_eq!(data.tools.ip.cidr, 24);
    assert_eq!(data.tools.ip.copied_key, None);
}

fn playing(can_seek: bool) -> BarData {
    let mut data = BarData::default();
    super::super::actions_view::sample(&mut data);
    if let Some(m) = &mut data.actions.music {
        (m.progress, m.duration_ms, m.can_seek) = (Some(0.5), 200_000, can_seek);
    }
    data
}

#[test]
fn the_volume_popup_mutes_and_names_the_state() {
    let mut data = BarData::default();
    data.system.volume = Some(0.4);
    for (muted, name) in [(false, "Mute"), (true, "Unmute")] {
        data.system.muted = muted;
        let height = super::super::view::VOLUME_SIZE_DIP.1 as f32;
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, 320.0, height),
            |ui| {
                super::super::view::panel(ui, &data, PanelKind::Volume);
            },
        );
        let hit = session.frame().hits.iter().find(|h| h.action == Some(Msg::ToggleMute)).expect("a mute button");
        assert_eq!(hit.name, name);
        assert!((8.0..=24.0).contains(&(height - hit.rect.bottom())), "the card ends under the button");
    }
}

#[test]
fn the_progress_line_is_a_slider_only_where_the_player_seeks() {
    let line = |can_seek| {
        let f = frame(&playing(can_seek), PanelKind::Music);
        let node = f.a11y_nodes.iter().find(|n| n.name == "Playback position").expect("a progress line").clone();
        (node.role, node.value.unwrap_or_default())
    };
    assert_eq!(line(true), (Role::Slider, "1:40 / 3:20".into()));
    assert_eq!(line(false).0, Role::ProgressBar);
}

#[test]
fn arrows_move_the_track_five_seconds() {
    let (mut popups, mut data) = (Popups::default(), playing(true));
    let seek = |at| KeyOutcome::Send(Msg::Action(ActionMsg::Media(MediaCommand::Seek(at))));
    for (key, at) in [(Key::Right, 105_000), (Key::Left, 95_000), (Key::Home, 0), (Key::End, 200_000)] {
        assert_eq!(popups.key(PanelKind::Music, (key, false, false), None, &mut data), seek(at));
    }
    let mut data = playing(false);
    assert_eq!(popups.key(PanelKind::Music, (Key::Right, false, false), None, &mut data), KeyOutcome::Handled);
}

#[test]
fn system_load_fits_its_card_and_says_every_reading() {
    let mut data = BarData::default();
    data.readings.cpu = Some(37.0);
    data.readings.ram = Some(68.0);
    data.readings.cores = Some(8);
    data.readings.ram_bytes = Some((8 << 30, 16 << 30));
    data.readings.disks = vec![("C:".into(), 1 << 30, 4 << 30)];
    let f = frame(&data, PanelKind::SystemLoad);
    let value = |name: &str| f.a11y_nodes.iter().find(|n| n.name == name).and_then(|n| n.value.clone());
    assert_eq!(value("Processor (CPU)").as_deref(), Some("37% Threads: 8"));
    assert_eq!(value("Memory (RAM)").as_deref(), Some("68% 8.0 / 16.0 GB"));
    assert_eq!(value("Graphics processor (GPU)").as_deref(), Some("—"));
    assert!(f.a11y_nodes.iter().any(|n| n.name.starts_with("C: Free: 3.0 of 4.0")));
    let (_, h) = size(PanelKind::SystemLoad, &data).unwrap();
    assert!(f.a11y_nodes.iter().all(|n| n.rect.bottom() <= h as f32 + 0.5));
}

#[test]
fn every_state_of_the_speed_test_fits_its_card_and_names_its_buttons() {
    let start = |confirmed| SpeedMsg::Start { confirmed };
    for (state, wanted) in [
        ("idle", vec![start(false)]),
        ("metered", vec![start(true), SpeedMsg::Stop]),
        ("ping", vec![SpeedMsg::Stop]),
        ("running", vec![SpeedMsg::Stop]),
        ("result", vec![start(false), SpeedMsg::Clear, SpeedMsg::All(true)]),
        ("vpn", vec![start(false)]),
        ("error", vec![start(false)]),
        ("history", vec![SpeedMsg::All(false), SpeedMsg::Clear]),
    ] {
        let data = BarData { speed: speed_sample(state), ..Default::default() };
        let f = frame(&data, PanelKind::Network);
        let (w, h) = size(PanelKind::Network, &data).unwrap();
        for n in &f.a11y_nodes {
            assert!(!n.name.trim().is_empty(), "{state}");
            assert!(n.rect.bottom() <= h as f32 && n.rect.right() <= w as f32, "{state}: {}", n.name);
        }
        for msg in wanted.into_iter().chain([SpeedMsg::Close]) {
            assert!(f.hits.iter().any(|h| h.action == Some(Msg::Speed(msg))), "{state}: {msg:?}");
        }
    }
    let names = |state| -> Vec<String> {
        let data = BarData { speed: speed_sample(state), ..Default::default() };
        frame(&data, PanelKind::Network).a11y_nodes.into_iter().map(|n| n.name).collect()
    };
    let result = names("vpn");
    for text in ["Upload: 62.8 Mbit/s", "Server: Kyiv (KBP)", "Measured through the VPN", "Ping is measured over HTTP"]
    {
        assert!(result.iter().any(|n| n == text), "{text}: {result:?}");
    }
}

#[test]
fn system_load_leads_to_the_speed_test() {
    assert!(actions(&BarData::default(), PanelKind::SystemLoad).contains(&Msg::Open(PanelKind::Network)));
}

fn chooser() -> BarData {
    let mut data = BarData::default();
    crate::shell::music_player::sample(&mut data.actions.player, &mut data.images, false);
    data
}

fn names(data: &BarData) -> Vec<String> {
    let rows = frame(data, PanelKind::Player).a11y_nodes;
    rows.into_iter().filter(|n| n.role == Role::MenuItem).map(|n| n.name).collect()
}

#[test]
fn the_player_chooser_offers_what_was_found_and_any_app() {
    let mut data = chooser();
    const ECHO: &str = "Echo radio / music panel";
    const NOTHING: &str = "Don't open anything";
    assert_eq!(names(&data), ["Spotify", "Deezer", "YouTube Music", "VLC media player", ECHO, NOTHING]);
    let sent = actions(&data, PanelKind::Player);
    for msg in [
        PlayerMsg::Pick(0),
        PlayerMsg::Pick(3),
        PlayerMsg::Echo,
        PlayerMsg::Nothing,
        PlayerMsg::Other,
        PlayerMsg::Close,
    ] {
        assert!(sent.contains(&Msg::Player(msg)), "{msg:?}");
    }
    let says = |data: &BarData, line: &str| frame(data, PanelKind::Player).a11y_nodes.iter().any(|n| n.name == line);
    // Nothing found: it says so, and any app can still be taken.
    data.actions.player.found = Some(Vec::new());
    assert!(says(&data, "No music players found on this PC"));
    assert_eq!(names(&data), [ECHO, NOTHING]);
    let checked = |data: &BarData, label: &str| {
        let nodes = frame(data, PanelKind::Player).a11y_nodes;
        nodes.into_iter().any(|n| n.name == label && n.checked == Some(true))
    };
    assert!(!checked(&data, NOTHING));
    data.actions.player.choice = echo_core::hub::PlayerChoice::Nothing;
    assert!(checked(&data, NOTHING));
    data.actions.player.choice = echo_core::hub::PlayerChoice::Echo;
    assert!(checked(&data, ECHO));
    assert!(actions(&data, PanelKind::Player).contains(&Msg::Player(PlayerMsg::Other)));
    data.actions.player.found = None;
    assert!(says(&data, "Loading…"));
    data.actions.player.note = "Spotify did not start".into();
    assert!(says(&data, "Spotify did not start"));
}

#[test]
fn the_player_chooser_works_from_the_keyboard() {
    let (mut popups, mut data) = (Popups::default(), chooser());
    let kind = PanelKind::Player;
    let key = |k| (k, false, false);
    let pick = |i| KeyOutcome::Send(Msg::Player(PlayerMsg::Pick(i)));
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), KeyOutcome::Panel);
    popups.key(kind, key(Key::Down), None, &mut data);
    popups.key(kind, key(Key::Down), None, &mut data);
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), pick(1));
    // Echo radio and "Don't open anything" are the last two rows, with players and without.
    for _ in 0..9 {
        popups.key(kind, key(Key::Down), None, &mut data);
    }
    let echo = KeyOutcome::Send(Msg::Player(PlayerMsg::Echo));
    let nothing = KeyOutcome::Send(Msg::Player(PlayerMsg::Nothing));
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), nothing);
    popups.key(kind, key(Key::Up), None, &mut data);
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), echo);
    // Picked while the players were still looked for: the row under it is another one now.
    let (found, apps) = (data.actions.player.found.take().unwrap(), data.actions.player.apps.clone());
    popups.key(kind, key(Key::Down), None, &mut data);
    popups.key(kind, key(Key::Down), None, &mut data);
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), nothing);
    data.actions.player.loaded(found, apps);
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), KeyOutcome::Panel);
    popups.key(kind, key(Key::Down), None, &mut data);
    // After Tab, Enter belongs to the focused button.
    popups.key(kind, key(Key::Tab), None, &mut data);
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), KeyOutcome::Panel);

    data.actions.player.apply(PlayerMsg::Other);
    assert_eq!(names(&data).len(), 7, "the rest by the wheel");
    data.actions.player.apply(PlayerMsg::Wheel(9.0));
    assert_eq!(names(&data).last().map(String::as_str), Some("Terminal"));
    for ch in "note".chars() {
        popups.typed(kind, ch, &mut data);
    }
    assert_eq!(names(&data), ["Notepad"]);
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), pick(0));
    let picked = crate::shell::music_player::picked(&data.actions.player, PlayerMsg::Pick(0));
    assert_eq!(picked.unwrap().name, "Notepad");
    popups.typed(kind, 'x', &mut data);
    assert!(names(&data).is_empty());
    assert_eq!(popups.key(kind, key(Key::Enter), None, &mut data), KeyOutcome::Panel);
    // Escape goes back first, then closes.
    assert!(popups.escape(kind, &mut data) && !popups.escape(kind, &mut data));
    assert_eq!(names(&data).len(), 6);
}

#[test]
fn popup_field_caret_moves_past_trailing_space() {
    let gfx = echo_gfx::Gfx::new().expect("gfx");
    let caret_x = |text: &str| {
        let mut data = BarData::default();
        data.tools.calculator.input = echo_core::textbox::TextBox::from_text(text);
        let (w, h) = size(PanelKind::Calculator, &data).expect("calculator popup");
        let mut session = Session::new();
        let mut canvas = crate::shell::canvas::MeasuredCanvas::new(&gfx);
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            super::super::view::panel(ui, &data, PanelKind::Calculator);
        });
        canvas
            .rec
            .ops
            .iter()
            .find_map(|op| match op {
                echo_ui::DrawOp::FillRRect { rect, .. } if (rect.w - 1.5).abs() < 0.01 => Some(rect.x),
                _ => None,
            })
            .expect("caret rect")
    };
    assert!(caret_x("12 ") > caret_x("12"));
}

#[test]
fn empty_popup_fields_draw_caret_at_start_with_placeholder() {
    let inspect = |data: &BarData, kind: PanelKind| {
        let (w, h) = size(kind, data).expect("popup size");
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            super::super::view::panel(ui, data, kind);
        });
        let field_rect = session.frame().hits.iter().find(|h| h.role == Role::Edit).expect("field hit").rect;
        let caret = canvas.ops.iter().find_map(|op| match op {
            echo_ui::DrawOp::FillRRect { rect, .. } if (rect.w - 1.5).abs() < 0.01 => Some(*rect),
            _ => None,
        });
        let texts: Vec<_> = canvas
            .ops
            .iter()
            .filter_map(|op| match op {
                echo_ui::DrawOp::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        (field_rect, caret, texts)
    };

    let mut data = BarData::default();
    for (kind, placeholder) in
        [(PanelKind::Timer, tr("Custom min")), (PanelKind::Calculator, tr("Enter expression (e.g., 145 * 12 / 4)"))]
    {
        let (field_rect, caret, texts) = inspect(&data, kind);
        let caret = caret.expect("caret when empty");
        assert!((caret.x - field_rect.x).abs() < 0.01, "{kind:?}");
        assert!(texts.iter().any(|t| t == placeholder), "{kind:?}: {texts:?}");
    }

    data.actions.player.apply(PlayerMsg::Other);
    let (field_rect, caret, texts) = inspect(&data, PanelKind::Player);
    assert!((caret.expect("player empty caret").x - field_rect.x).abs() < 0.01);
    assert!(texts.iter().any(|t| t == tr("Search apps")));

    data.weather_card.edit = Some(TextBox::new());
    let (field_rect, caret, texts) = inspect(&data, PanelKind::Weather);
    assert!((caret.expect("weather empty caret").x - field_rect.x).abs() < 0.01);
    assert!(texts.iter().any(|t| t == tr("City")));
}

#[test]
fn disabled_popup_field_draws_no_caret() {
    for initial in ["", "123"] {
        let mut tb = TextBox::from_text(initial);
        let mut session = Session::<Msg>::new();
        let mut canvas = RecordingCanvas::new();
        let bounds = Rect::new(0.0, 0.0, 200.0, 40.0);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            ui.disabled(true, |ui| {
                field(ui, Rect::new(10.0, 5.0, 180.0, 30.0), "Disabled", &mut tb, "Hint", TextStyle::new(13.0, 400));
            });
        });
        assert!(!canvas
            .ops
            .iter()
            .any(|op| matches!(op, echo_ui::DrawOp::FillRRect { rect, .. } if (rect.w - 1.5).abs() < 0.01)));
    }
}

#[test]
fn clicking_and_dragging_in_popup_field_moves_caret_to_nearest_character() {
    use echo_ui::{Button, Point};

    let run = |data: &mut BarData, kind: PanelKind, tb: fn(&BarData) -> &TextBox| {
        let (w, h) = size(kind, data).expect("popup size");
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut session = Session::new();
        let paint_with = |session: &mut Session<Msg>, data: &mut BarData, input: &Input| {
            let events = session.step(input);
            let mut canvas = RecordingCanvas::new();
            session.paint(&mut canvas, &Theme::dark(), 1.0, input, &events, bounds, |ui| {
                super::super::view::panel_mut(ui, data, kind);
            });
            canvas.ops
        };

        paint_with(&mut session, data, &Input::default());
        let field_rect = session.frame().hits.iter().find(|h| h.role == Role::Edit).expect("field hit").rect;

        let p2 = Point::new(field_rect.x + 14.0, field_rect.center().y);
        let ops = paint_with(&mut session, data, &Input::at(p2).press(Button::Left));
        assert_eq!(tb(data).caret(), 2, "{kind:?}");
        assert_eq!(tb(data).selection(), 2..2, "{kind:?}");
        let caret_x = ops
            .iter()
            .find_map(|op| match op {
                echo_ui::DrawOp::FillRRect { rect, .. } if (rect.w - 1.5).abs() < 0.01 => Some(rect.x),
                _ => None,
            })
            .expect("caret rect");
        assert!((caret_x - (field_rect.x + 13.0)).abs() < 0.01, "{kind:?}");
        paint_with(&mut session, data, &Input::at(p2).release(Button::Left));
        assert_eq!(tb(data).caret(), 2, "{kind:?}");

        let p1 = Point::new(field_rect.x + 6.5, field_rect.center().y);
        let p4 = Point::new(field_rect.x + 26.0, field_rect.center().y);
        paint_with(&mut session, data, &Input::at(p1).press(Button::Left));
        assert_eq!(tb(data).caret(), 1, "{kind:?}");
        paint_with(&mut session, data, &Input::at(p4).hold(Button::Left));
        assert_eq!(tb(data).selection(), 1..4, "{kind:?}");
        paint_with(&mut session, data, &Input::at(p4).release(Button::Left));
        assert_eq!(tb(data).selection(), 1..4, "{kind:?}");

        let p3 = Point::new(field_rect.x + 20.0, field_rect.center().y);
        paint_with(&mut session, data, &Input::at(p3).press(Button::Left).release(Button::Left));
        assert_eq!(tb(data).caret(), 3, "{kind:?}");
        assert_eq!(tb(data).selection(), 3..3, "{kind:?}");
    };

    let mut data = BarData { timer_custom: TextBox::from_text("12345"), ..Default::default() };
    run(&mut data, PanelKind::Timer, |d| &d.timer_custom);

    data.tools.calculator.input = TextBox::from_text("12345");
    run(&mut data, PanelKind::Calculator, |d| &d.tools.calculator.input);

    data.actions.player.apply(PlayerMsg::Other);
    data.actions.player.query = TextBox::from_text("12345");
    run(&mut data, PanelKind::Player, |d| &d.actions.player.query);

    data.weather_card.edit = Some(TextBox::from_text("12345"));
    run(&mut data, PanelKind::Weather, |d| d.weather_card.edit.as_ref().unwrap());
}

#[test]
fn downloads_popup_offers_open_reveal_folder_and_empty_loading_states() {
    use echo_core::downloads::{DownloadsData, DownloadsStatus};
    let mut data = BarData::default();
    let empty_actions = actions(&data, PanelKind::Downloads);
    assert!(empty_actions.contains(&Msg::Tool(ToolMsg::Close)));
    assert!(!empty_actions.contains(&Msg::Tool(ToolMsg::DownloadOpen(0))));

    data.tools.downloads = DownloadsData {
        status: DownloadsStatus::Ready,
        folder: Some(r"C:\Users\you\Downloads".into()),
        ..Default::default()
    };
    let empty_ready = actions(&data, PanelKind::Downloads);
    assert_eq!(empty_ready.iter().filter(|m| **m == Msg::Tool(ToolMsg::DownloadsOpenFolder)).count(), 2);

    crate::shell::bar_tools::sample(&mut data);
    let offered = actions(&data, PanelKind::Downloads);
    assert!(offered.contains(&Msg::Tool(ToolMsg::DownloadsOpenFolder)));
    assert!(offered.contains(&Msg::Tool(ToolMsg::DownloadOpen(0))));
    assert!(offered.contains(&Msg::Tool(ToolMsg::DownloadReveal(0))));
}
