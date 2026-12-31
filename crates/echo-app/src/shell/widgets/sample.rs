//! Every widget with made-up data, for `--render widgets`.

use super::view;
use crate::shell::canvas::PainterCanvas;
use echo_core::commands::plan::ExecPlan;
use echo_core::i18n::tr;
use echo_core::widgets::{
    ipcalc, map, password, sudoku, Cmd, FileRow, FlowRow, Hardware, Load, NewsArticle, NewsData, ProjectRow, RateRow,
    Rates, TermStatus, Weather, Widget,
};
use echo_ui::{Input, Rect, Session, Theme};
use std::path::Path;

const NOW: i64 = 1_000_000_000;
const COLUMN: f32 = 420.0;
const GAP: f32 = 12.0;
const COLUMNS: usize = 3;

pub fn all() -> Vec<Widget> {
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    let rate = |code: &str, rate: f64, buy: Option<f64>, sell: Option<f64>| RateRow {
        code: code.to_string(),
        rate,
        quote: "UAH".into(),
        buy,
        sell,
        change_24h: None,
    };
    let mut stopwatch = echo_core::commands::timers::Stopwatch::default();
    stopwatch.act(NOW - 83_400, "start");
    stopwatch.act(NOW - 41_200, "lap");
    let file = |name: &str| FileRow { name: name.into(), path: format!(r"C:\Users\demo\Documents\{name}") };
    let project =
        |name: &str, kind: &str| ProjectRow { name: name.into(), path: format!(r"C:\code\{name}"), kind: kind.into() };
    vec![
        Widget::Calculator { expression: "1250 * 1.2".into(), result: Some("1500".into()) },
        Widget::Currency {
            crypto: false,
            query: (100.0, "USD".into(), "UAH".into()),
            state: Load::Ready(Rates {
                headline: "100.00 USD = 4150.00 UAH".into(),
                note: "NBU / PrivatBank".into(),
                date: "26.12.2026".into(),
                amount: 100.0,
                from: "USD".into(),
                to: "UAH".into(),
                rows: vec![pair("EUR", "43.20 UAH"), pair("GBP", "52.10 UAH"), pair("PLN", "10.15 UAH")],
                items: vec![
                    rate("USD", 41.50, Some(41.20), Some(41.80)),
                    rate("EUR", 43.20, Some(42.90), Some(43.60)),
                    rate("PLN", 10.15, Some(10.00), Some(10.35)),
                ],
            }),
        },
        Widget::Files { query: "report".into(), state: Load::Ready(vec![file("report.docx"), file("report-q3.xlsx")]) },
        Widget::Hardware {
            state: Load::Ready(Hardware {
                cpu: 23.0,
                ram_used_gb: 11.4,
                ram_total_gb: 32.0,
                disks: vec![("C:".into(), 612.0, 953.0)],
            }),
        },
        Widget::IpCalc { query: "192.168.1.1/24".into(), info: ipcalc::calculate_subnet("192.168.1.1/24", None) },
        Widget::Map {
            query: "Kyiv".into(),
            state: Load::Ready(Some(map::MapLocation {
                lat: map::DEFAULT_LAT,
                lon: map::DEFAULT_LON,
                display_name: map::DEFAULT_LOCATION_NAME.into(),
            })),
        },
        Widget::News {
            topic: "it".into(),
            state: Load::Ready(NewsData {
                topic: "it".into(),
                stale: false,
                articles: vec![
                    NewsArticle {
                        title: "Library robot returns every overdue book".into(),
                        link: "https://example.com/1".into(),
                        source: "Example Daily".into(),
                        pub_date: "1h ago".into(),
                        description: String::new(),
                    },
                    NewsArticle {
                        title: "Smart kettle admits the water had already boiled".into(),
                        link: "https://example.com/2".into(),
                        source: "Sample Wire".into(),
                        pub_date: "3h ago".into(),
                        description: String::new(),
                    },
                ],
            }),
        },
        Widget::Password {
            mode: password::PassMode::Password,
            pass_opts: password::PasswordOptions::default(),
            phrase_opts: password::PassphraseOptions::default(),
            state: Load::Ready("k9$mP2!xQ7vL#4zW".into()),
            history: vec!["k9$mP2!xQ7vL#4zW".into(), "A7#bC9!dE2@fG4".into()],
        },
        Widget::Projects { state: Load::Ready(vec![project("website", "node"), project("recipe-book", "rust")]) },
        Widget::Stopwatch { watch: stopwatch },
        Widget::Sudoku { difficulty: sudoku::Difficulty::Medium, clues: sudoku::Difficulty::Medium.clues() },
        Widget::Terminal {
            command: "ipconfig /all".into(),
            lines: vec!["Windows IP Configuration".into(), "   Host Name . . . : demo".into()],
            status: TermStatus::Ready,
            plan: Some(ExecPlan { program: "ipconfig".into(), args: vec![], line_filter: None }),
        },
        Widget::Text { title: tr("Calculator").into(), body: tr("Type /calc and an expression in the chat.").into() },
        Widget::timer(300, "tea", false, NOW - 95_000),
        Widget::Weather {
            city: None,
            state: Load::Ready(Weather {
                sky: Default::default(),
                hourly: Vec::new(),
                city: "Kyiv".into(),
                temp: -1.0,
                min: -5.0,
                max: 1.0,
                condition: tr("Cloudy").into(),
                wind: 6.3,
                humidity: 92,
            }),
        },
        Widget::Workflow {
            flows: Load::Ready(vec![FlowRow {
                alias: "work".into(),
                name: "Work".into(),
                description: "IDE + browser".into(),
            }]),
            run: None,
            progress: None,
            confirm: None,
        },
    ]
}

pub fn render(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let cards: Vec<_> = all().iter().map(|w| w.card(NOW)).collect();
    // Each card goes under the shortest column.
    let mut bottoms = [GAP; COLUMNS];
    let places: Vec<Rect> = cards
        .iter()
        .map(|card| {
            let column = (0..COLUMNS).min_by(|a, b| bottoms[*a].total_cmp(&bottoms[*b])).unwrap_or(0);
            let h = view::height(card);
            let rect = Rect::new(GAP + column as f32 * (COLUMN + GAP), bottoms[column], COLUMN, h);
            bottoms[column] += h + GAP;
            rect
        })
        .collect();
    let width = GAP + COLUMNS as f32 * (COLUMN + GAP);
    let height = bottoms.into_iter().fold(0.0, f32::max);
    let bg = theme.popup_solid;
    let bytes = echo_gfx::render_png(width, height, scale, None, |p| {
        let all = echo_gfx::Rect::new(0.0, 0.0, width, height);
        p.fill_rounded_rect(all, 0.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
        let mut canvas = PainterCanvas::new(p);
        let mut session = Session::<Cmd>::new();
        let bounds = Rect::new(0.0, 0.0, width, height);
        session.paint(&mut canvas, theme, scale, &Input::default(), &[], bounds, |ui| {
            for (i, (card, place)) in cards.iter().zip(&places).enumerate() {
                ui.with_id(&i.to_string(), |ui| view::paint(ui, card, *place, |cmd| cmd));
            }
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
