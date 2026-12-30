#![allow(dead_code)]
use echo_ui::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    A,
    B,
    C,
    Drag,
    Toggle,
    Row(usize),
}

pub const BOUNDS: Rect = Rect::new(0.0, 0.0, 300.0, 200.0);

pub fn at(x: f32, y: f32) -> Input {
    Input::at(Point::new(x, y))
}

pub fn run(s: &mut Session<Msg>, input: &Input, view: impl FnOnce(&mut Ui<'_, Msg>)) -> Vec<Event<Msg>> {
    let mut c = RecordingCanvas::new();
    s.run(&mut c, &Theme::dark(), 1.0, input, BOUNDS, view)
}

/// Hand-rolled golden: compares with tests/golden/<name>.txt; ECHO_UPDATE_GOLDEN=1 rewrites it.
pub fn assert_golden(name: &str, actual: &str) {
    let path = format!("{}/tests/golden/{name}.txt", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("ECHO_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing golden {path}; run with ECHO_UPDATE_GOLDEN=1"))
        .replace("\r\n", "\n");
    assert_eq!(actual.replace("\r\n", "\n"), want, "golden {name} differs (ECHO_UPDATE_GOLDEN=1 to accept)");
}
