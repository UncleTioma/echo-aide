mod common;
use common::*;
use echo_ui::*;

const CHAT: Topics = Topics::bit(2);
const CLOCK: Topics = Topics::bit(0);

/// The end-to-end shape of the loop: a tick with nothing changed never calls the painter.
fn tick(sched: &mut Scheduler<&'static str>, session: &mut Session<Msg>, input: Input, paints: &mut u32) {
    let events = session.step(&input);
    sched.mark(session.interaction.take_changed());
    sched.flush(|_surface| {
        *paints += 1;
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &input, &events, BOUNDS, |ui| {
            ui.button("x", Msg::A);
        });
    });
}

#[test]
fn tick_without_changes_creates_no_paint_calls_end_to_end() {
    let mut sched = Scheduler::new();
    sched.register("bar", CLOCK | Topics::INPUT);
    sched.register("chat", CHAT | Topics::INPUT);
    let mut session: Session<Msg> = Session::new();
    let mut paints = 0;
    // First paint comes from an explicit topic (a surface appearing), then the loop goes quiet.
    sched.mark(Topics::ALL);
    tick(&mut sched, &mut session, Input::default(), &mut paints);
    assert_eq!(paints, 2);
    paints = 0;
    for _ in 0..50 {
        tick(&mut sched, &mut session, Input::default(), &mut paints);
    }
    assert_eq!(paints, 0, "idle ticks must not repaint");
    sched.mark(CLOCK);
    tick(&mut sched, &mut session, Input::default(), &mut paints);
    assert_eq!(paints, 1, "only the bar cares about the clock");
    // Hover over the button (INPUT topic): both surfaces opted in.
    tick(&mut sched, &mut session, at(10.0, 10.0), &mut paints);
    assert_eq!(paints, 3);
}

#[test]
fn virtual_list_paints_and_records_only_visible_strip() {
    let list = VirtualList::new(100_000, 30.0);
    let mut s = Session::new();
    let mut painted = Vec::new();
    let mut canvas = RecordingCanvas::new();
    s.run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), BOUNDS, |ui| {
        let vp = Rect::new(0.0, 0.0, 300.0, 200.0);
        ui.virtual_list(&list, vp, 30.0 * 5000.0 + 10.0, |ui, i, r| {
            painted.push(i);
            ui.list_row_at(r, &format!("Item {i}"), false, Msg::Row(i));
        });
    });
    assert!(painted.len() <= 12, "painted {} items", painted.len());
    assert!(painted.contains(&5000) && painted.contains(&5006));
    assert_eq!(s.frame().hits.len(), painted.len());
    assert_eq!(canvas.count(|o| matches!(o, DrawOp::Text { .. })), painted.len());
    // Ids follow the item index, not the draw order: scroll by one item, item 5003 keeps its id.
    let id_before = s.frame().hits.iter().find(|h| h.name == "Item 5003").unwrap().id;
    let mut canvas = RecordingCanvas::new();
    s.run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), BOUNDS, |ui| {
        let vp = Rect::new(0.0, 0.0, 300.0, 200.0);
        ui.virtual_list(&list, vp, 30.0 * 5001.0 + 10.0, |ui, i, r| {
            ui.list_row_at(r, &format!("Item {i}"), false, Msg::Row(i));
        });
    });
    let id_after = s.frame().hits.iter().find(|h| h.name == "Item 5003").unwrap().id;
    assert_eq!(id_before, id_after);
}

#[test]
fn clicking_a_virtual_row_reports_its_action() {
    let list = VirtualList::new(1000, 30.0);
    let view = |ui: &mut Ui<'_, Msg>| {
        ui.virtual_list(&list, Rect::new(0.0, 0.0, 300.0, 100.0), 300.0, |ui, i, r| {
            ui.list_row_at(r, &format!("Item {i}"), false, Msg::Row(i));
        });
    };
    let mut s = Session::new();
    run(&mut s, &Input::default(), view);
    run(&mut s, &at(10.0, 35.0).press(Button::Left), view);
    let ev = run(&mut s, &at(10.0, 35.0).release(Button::Left), view);
    // scroll 300 → item 10 at y 0..30, item 11 at 30..60
    assert!(ev.iter().any(|e| matches!(e, Event::Click { action: Some(Msg::Row(11)), .. })));
}
