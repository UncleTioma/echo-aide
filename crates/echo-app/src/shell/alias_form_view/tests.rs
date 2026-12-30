//! Unit tests ported from `AliasesWidget.test.tsx`, `aliasesSafety.test.ts`, `AliasPopup.test.tsx`, and `useAliasForm.test.ts`.

use echo_core::{
    alias_form::{filter_workflows, is_protected_workflow, step_count_label_for_lang, AliasForm, FormMode},
    i18n::Language,
    workflows::{StepType, WorkflowAlias, WorkflowStep},
};
use echo_ui::{Button, Input, Key, KeyPress, Mods, Point, RecordingCanvas, Rect, Session, Theme};

use super::super::chat::chat_theme;
use super::*;

fn sample_wf(id: &str, name: &str, alias: &str, steps: Vec<WorkflowStep>) -> WorkflowAlias {
    WorkflowAlias {
        id: id.into(),
        name: name.into(),
        alias: alias.into(),
        description: String::new(),
        icon: "rocket".into(),
        steps,
        ..Default::default()
    }
}

fn step(kind: StepType, target: &str) -> WorkflowStep {
    WorkflowStep { kind, target: target.into(), ..Default::default() }
}

fn run_frame(session: &mut Session<()>, panel: &mut AliasesPanel, theme: &Theme, bounds: Rect, input: &Input) {
    let ev = session.step(input);
    let mut canvas = RecordingCanvas::new();
    let mut changed = false;
    session.paint(&mut canvas, theme, 1.0, input, &ev, bounds, |ui| changed = panel.paint(ui, bounds, ()));
    if changed {
        let mut canvas = RecordingCanvas::new();
        let follow = session.step(&Input::default());
        session.paint(&mut canvas, theme, 1.0, &Input::default(), &follow, bounds, |ui| {
            let _ = panel.paint(ui, bounds, ());
        });
    }
}

fn click_left(session: &mut Session<()>, panel: &mut AliasesPanel, theme: &Theme, bounds: Rect, pt: Point) {
    run_frame(session, panel, theme, bounds, &Input::at(pt).press(Button::Left));
    run_frame(session, panel, theme, bounds, &Input::at(pt).release(Button::Left));
}

fn click_right(session: &mut Session<()>, panel: &mut AliasesPanel, theme: &Theme, bounds: Rect, pt: Point) {
    run_frame(session, panel, theme, bounds, &Input::at(pt).press(Button::Right));
    run_frame(session, panel, theme, bounds, &Input::at(pt).release(Button::Right));
}

#[test]
fn workflow_preflight_protection_matches_old_echo() {
    for target in [
        "rmdir /s /q temp_project",
        "rm -rf temp",
        "Remove-Item temp",
        r"reg delete HKCU\Test",
        "format D:",
        "echo /s /q",
    ] {
        let wf = sample_wf("one", "Test", "my_workflow", vec![step(StepType::Command, target)]);
        assert!(is_protected_workflow(&wf), "expected protected for `{target}`");
    }
    for target in ["shutdown", "restart", "sleep", "hibernate", "empty_recycle_bin", "logoff", "signout"] {
        let wf = sample_wf("one", "Test", "my_workflow", vec![step(StepType::SysAction, target)]);
        assert!(is_protected_workflow(&wf), "expected protected for sys_action `{target}`");
    }
    for (kind, target) in [
        (StepType::Command, "npm run build"),
        (StepType::App, "deploy_script.bat"),
        (StepType::Command, "echo stay_open"),
        (StepType::Url, "https://calendar.google.com"),
        (StepType::Speak, "rm -rf"),
        (StepType::SysAction, "lock"),
    ] {
        let wf = sample_wf("one", "Test", "my_workflow", vec![step(kind, target)]);
        assert!(!is_protected_workflow(&wf), "unexpected preflight for `{target}`");
    }
}

#[test]
fn form_validation_and_step_reordering_preserve_original() {
    let original = sample_wf(
        "one",
        "Work",
        "work",
        vec![step(StepType::Url, "https://example.com"), step(StepType::Speak, "Hello")],
    );
    let mut bad = AliasForm::from_workflow(
        WorkflowAlias { id: String::new(), name: String::new(), alias: "WORK".into(), ..Default::default() },
        FormMode::Alias,
    );
    assert!(!bad.validate(std::slice::from_ref(&original), &[], Language::En));
    assert!(bad.errors.name.is_some());
    assert!(bad.errors.alias.is_some());
    assert!(bad.errors.steps.is_some());

    let mut form = AliasForm::from_workflow(original.clone(), FormMode::Alias);
    form.name = TextBox::from_text("  Edited  ");
    form.alias = TextBox::from_text("  EDIT  ");
    form.move_step(1, true);
    assert!(form.validate(std::slice::from_ref(&original), &[], Language::En));
    let saved = form.to_workflow();
    assert_eq!(saved.name, "Edited");
    assert_eq!(saved.alias, "edit");
    assert_eq!(saved.steps[0].kind, StepType::Speak);
    assert_eq!(saved.steps[1].kind, StepType::Url);
    assert_eq!(original.steps[0].kind, StepType::Url);
}

#[test]
fn browse_cancellation_retains_target_and_save_error_keeps_draft() {
    let original = sample_wf("wf1", "Work", "work", vec![step(StepType::Folder, "")]);
    let mut panel = AliasesPanel::new(FormMode::Alias);
    panel.open_edit(original.clone());
    panel.browsing = true;
    panel.set_browse_result(0, Some("D:/projects".into()));
    assert!(!panel.browsing);
    panel.browsing = true;
    panel.set_browse_result(0, Some(String::new()));
    if let PanelView::Form(f) = &mut panel.view {
        assert_eq!(f.steps[0].target.text(), "D:/projects");
        f.alias = TextBox::from_text("other");
    } else {
        panic!("expected form view");
    }
    panel.saving = true;
    panel.set_save_result(Err("Alias already exists".into()));
    assert!(!panel.saving);
    match &panel.view {
        PanelView::Form(f) => {
            assert_eq!(f.server_error, "Alias already exists");
            assert_eq!(f.alias.text(), "other");
        }
        other => panic!("expected form to stay open, got {other:?}"),
    }
}

#[test]
fn templates_escape_hold_open_and_test_result_behave_like_old_echo() {
    let original = sample_wf("wf1", "Work", "work", vec![step(StepType::Speak, "Hello")]);
    let mut panel = AliasesPanel::new(FormMode::Alias);
    panel.set_workflows(vec![original.clone()]);

    panel.open_template("Work mode", &[StepType::App, StepType::Url, StepType::Project]);
    assert!(matches!(panel.view, PanelView::Form(_)));
    if let PanelView::Form(f) = &panel.view {
        assert_eq!(f.steps.len(), 3);
        assert!(f.steps.iter().all(|s| s.target.text().is_empty()));
    }
    // Escape returns to list, next Escape closes popover (handled by host).
    assert!(panel.escape());
    assert!(matches!(panel.view, PanelView::List));
    assert!(!panel.hold_open());
    assert!(!panel.escape());

    // Busy saving holds open and blocks Escape.
    panel.open_edit(original);
    assert!(!panel.hold_open());
    if let PanelView::Form(f) = &mut panel.view {
        assert!(!f.is_dirty());
        f.name = TextBox::from_text("Draft");
        assert!(f.is_dirty());
    }
    assert!(panel.hold_open());
    panel.saving = true;
    assert!(panel.escape());
    assert!(matches!(panel.view, PanelView::Form(_)));
    panel.set_save_result(Ok(()));
    assert!(matches!(panel.view, PanelView::List));
    assert!(!panel.hold_open());

    // Test alias output lands in run_result and resets running_test.
    panel.open_edit(sample_wf("wf1", "Work", "work", vec![step(StepType::Speak, "Hello")]));
    panel.running_test = true;
    panel.set_test_result("wf1", Ok("Alias finished".into()));
    assert!(!panel.running_test);
    if let PanelView::Form(f) = &panel.view {
        assert_eq!(f.run_result, "Alias finished");
    }
}

#[test]
fn bar_popup_filters_runs_in_place_ignores_reclick_and_guards_protected() {
    let workflows = vec![
        WorkflowAlias {
            id: "wf_1".into(),
            name: "Build and Deploy".into(),
            alias: "deploy".into(),
            description: "Builds frontend and deploys app".into(),
            steps: vec![step(StepType::Command, "npm run build")],
            ..Default::default()
        },
        WorkflowAlias {
            id: "wf_3".into(),
            name: "Clean Workspace".into(),
            alias: "clean".into(),
            description: "Closes temporary tabs".into(),
            steps: vec![step(StepType::SysAction, "empty_recycle_bin")],
            ..Default::default()
        },
    ];
    assert_eq!(filter_workflows(&workflows, "Deploy").len(), 1);
    assert_eq!(filter_workflows(&workflows, "/clean")[0].1.id, "wf_3");

    let mut panel = AliasesPanel::new(FormMode::Workflow);
    panel.set_workflows(workflows);
    let mut session = Session::<()>::new();
    let theme = Theme::dark();
    let bounds = Rect::new(0.0, 0.0, 440.0, 320.0);
    run_frame(&mut session, &mut panel, &theme, bounds, &Input::default());

    // Click safe row 0 -> runs in place and ignores duplicate press while Running.
    let row0 = Point::new(80.0, 110.0);
    click_left(&mut session, &mut panel, &theme, bounds, row0);
    let eff = panel.take_effects();
    assert!(matches!(eff.as_slice(), [AliasEffect::Run(wf)] if wf.id == "wf_1"));
    assert!(matches!(panel.runs.get("wf_1"), Some(RunState::Running(_))));

    click_left(&mut session, &mut panel, &theme, bounds, row0);
    assert!(panel.take_effects().is_empty());

    // Right-click row 1 ("Clean Workspace", protected) -> RowMenu -> Enter runs ConfirmRun.
    let row1 = Point::new(80.0, 160.0);
    click_right(&mut session, &mut panel, &theme, bounds, row1);
    assert!(panel.row_menu.is_some());
    let down = Input::default().with_key(KeyPress { key: Key::Down, mods: Mods::default() });
    let enter = Input::default().with_key(KeyPress { key: Key::Enter, mods: Mods::default() });
    run_frame(&mut session, &mut panel, &theme, bounds, &down);
    run_frame(&mut session, &mut panel, &theme, bounds, &enter);
    assert!(panel.row_menu.is_none());
    assert!(matches!(panel.view, PanelView::ConfirmRun(1)));
}

#[test]
fn bar_popup_keyboard_context_menu_supports_edit_and_delete_confirm() {
    let mut panel = AliasesPanel::new(FormMode::Workflow);
    panel.set_workflows(vec![sample_wf("wf_1", "Build", "build", vec![step(StepType::App, "code")])]);
    let mut session = Session::<()>::new();
    let theme = Theme::dark();
    let bounds = Rect::new(0.0, 0.0, 440.0, 260.0);
    run_frame(&mut session, &mut panel, &theme, bounds, &Input::default());

    // Tab through Search -> first row run button.
    let tab = Input::default().with_key(KeyPress { key: Key::Tab, mods: Mods::default() });
    run_frame(&mut session, &mut panel, &theme, bounds, &tab);
    run_frame(&mut session, &mut panel, &theme, bounds, &tab);

    panel.trigger_context_menu();
    run_frame(&mut session, &mut panel, &theme, bounds, &Input::default());
    assert!(panel.row_menu.is_some());

    // Down twice over Run (highlight starts at 0 -> 1 Edit -> skip Sep 2 -> 3 Delete) + Enter opens ConfirmDelete.
    let down = Input::default().with_key(KeyPress { key: Key::Down, mods: Mods::default() });
    let enter = Input::default().with_key(KeyPress { key: Key::Enter, mods: Mods::default() });
    run_frame(&mut session, &mut panel, &theme, bounds, &down);
    run_frame(&mut session, &mut panel, &theme, bounds, &down);
    run_frame(&mut session, &mut panel, &theme, bounds, &enter);
    assert!(matches!(panel.view, PanelView::ConfirmDelete(0)));
}

#[test]
fn light_and_dark_themes_render_form_and_menus_without_panicking() {
    for base in [Theme::dark(), Theme::light()] {
        for mode in [FormMode::Alias, FormMode::Workflow] {
            let theme = if mode == FormMode::Alias { chat_theme(&base) } else { base.clone() };
            let mut panel = sample_panel(mode);
            let (w, h) = panel.size_dip();
            let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
            let mut session = Session::<()>::new();
            run_frame(&mut session, &mut panel, &theme, bounds, &Input::default());

            let mut menu_panel = sample_panel_with_menu(mode);
            let (mw, mh) = menu_panel.size_dip();
            let mbounds = Rect::new(0.0, 0.0, mw as f32, mh as f32);
            let mut msession = Session::<()>::new();
            run_frame(&mut msession, &mut menu_panel, &theme, mbounds, &Input::default());
            assert!(menu_panel.row_menu.is_some());
        }
    }
}

#[test]
fn step_counter_declines_english() {
    for (n, want) in [
        (0, "0 steps"),
        (1, "1 step"),
        (2, "2 steps"),
        (4, "4 steps"),
        (5, "5 steps"),
        (11, "11 steps"),
        (21, "21 steps"),
    ] {
        assert_eq!(step_count_label_for_lang(n, Language::En), want);
    }
}
