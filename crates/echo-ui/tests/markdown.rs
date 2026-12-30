mod common;
use common::assert_golden;
use echo_ui::*;

fn render_golden(name: &str, src: &str, width: f32) {
    let mut md = Markdown::parse(src);
    let mut c = RecordingCanvas::new();
    let h = md.layout(width, &Theme::dark(), &mut c);
    assert!(h > 0.0, "expected positive height for {name}");
    md.paint(Point::new(0.0, 0.0), &mut c);
    assert_golden(name, &c.to_text());
}

#[test]
fn golden_headings_and_inline() {
    render_golden(
        "md_headings_and_inline",
        "# H1\n\n## H2\n\n### H3\n\n#### H4\n\n**Bold** *italic* ~~strike~~ `code` [link](https://echo.local) $x^2$  \nNext line\n\n---\n\n![alt](img.png)",
        400.0,
    );
}

#[test]
fn golden_lists_and_quotes() {
    render_golden(
        "md_lists_and_quotes",
        "- Bullet one\n  1. Sub A\n  2. Sub B\n- [x] Done\n- [ ] Todo\n\n> Quoted line",
        300.0,
    );
}

#[test]
fn golden_code_blocks() {
    render_golden(
        "md_code_blocks",
        "```rust\nlet a = 1;\nlet b = 2;\n```\n\n    plain\n    code",
        300.0,
    );
}

#[test]
fn golden_ukrainian_paragraph() {
    render_golden(
        "md_ukrainian",
        "Привіт! Це перевірка переносу рядків кирилицею та 🇺🇦 емодзі.",
        140.0,
    );
}

#[test]
fn golden_long_table() {
    render_golden(
        "md_table",
        "| ID | Description | Sta |\n| :--- | :---: | ---: |\n| 1 | Alpha beta gamma delta | ok |\n| 2 | One two three four | go |\n| 3 | Five six seven eight | no |",
        200.0,
    );
}
