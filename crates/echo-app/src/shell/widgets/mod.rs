//! Widgets inside answers: the shared drawing and the work behind their buttons.

mod run;
pub(crate) use run::{hub_cached, hub_cached_for, hub_rates, hub_rates_for, news_feed};
pub mod map;
pub mod sample;
pub mod sudoku;
pub mod view;

#[cfg(test)]
pub use run::Backend;
pub use run::{Runner, TimerRequest};

use echo_core::i18n::tr;
use echo_core::slash::Action;
use echo_core::widgets::{Effect, Load, Widget};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Tabs of the companion panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideTab {
    Calculator,
    Currency,
    Hardware,
    Timer,
    Stopwatch,
    Files,
    Projects,
    Weather,
    Workflows,
    News,
    IpCalc,
    Password,
}

impl SideTab {
    #[allow(dead_code)]
    pub const ALL: [SideTab; 12] = [
        SideTab::Calculator,
        SideTab::Currency,
        SideTab::Hardware,
        SideTab::Timer,
        SideTab::Stopwatch,
        SideTab::Files,
        SideTab::Projects,
        SideTab::Weather,
        SideTab::Workflows,
        SideTab::News,
        SideTab::IpCalc,
        SideTab::Password,
    ];

    pub fn id(self) -> &'static str {
        match self {
            SideTab::Calculator => "side:calc",
            SideTab::Currency => "side:currency",
            SideTab::Hardware => "side:hardware",
            SideTab::Timer => "side:timer",
            SideTab::Stopwatch => "side:stopwatch",
            SideTab::Files => "side:files",
            SideTab::Projects => "side:projects",
            SideTab::Weather => "side:weather",
            SideTab::Workflows => "side:workflows",
            SideTab::News => "side:news",
            SideTab::IpCalc => "side:ipcalc",
            SideTab::Password => "side:password",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SideTab::Calculator => tr("Calculator"),
            SideTab::Currency => tr("Currency"),
            SideTab::Hardware => tr("System"),
            SideTab::Timer => tr("Timer"),
            SideTab::Stopwatch => tr("Stopwatch"),
            SideTab::Files => tr("Files"),
            SideTab::Projects => tr("Projects"),
            SideTab::Weather => tr("Weather"),
            SideTab::Workflows => tr("Workflows"),
            SideTab::News => tr("News"),
            SideTab::IpCalc => tr("IP Calc"),
            SideTab::Password => tr("Passwords"),
        }
    }

    /// The tab's starting widget and the work it needs.
    pub fn open(self, now_ms: i64) -> (Widget, Option<Effect>) {
        use echo_core::slash::{CurrencyQuery, StopwatchOp, WeatherQuery};
        let action = match self {
            SideTab::Calculator => {
                let title = tr("Calculator").into();
                return (Widget::Text { title, body: tr("Type /calc and an expression in the chat.").into() }, None);
            }
            SideTab::Files => {
                let state = Load::Failed(tr("Type a file name after /find.").into());
                return (Widget::Files { query: String::new(), state }, None);
            }
            SideTab::Timer => return (Widget::timer(0, "", false, now_ms), None),
            SideTab::Currency => Action::Currency { query: CurrencyQuery::Rates },
            SideTab::Hardware => Action::ShowStats,
            SideTab::Stopwatch => Action::Stopwatch { op: StopwatchOp::Reset },
            SideTab::Projects => Action::ProjectLauncher,
            SideTab::Weather => Action::Weather { query: WeatherQuery::Forecast { city: None } },
            SideTab::Workflows => Action::ListWorkflows,
            SideTab::News => Action::ShowNews { topic: "it".into() },
            SideTab::IpCalc => Action::IpCalc { query: "192.168.1.1/24".into() },
            SideTab::Password => Action::GeneratePassword { length: 16 },
        };
        Widget::from_action(&action, now_ms).unwrap_or_else(|| (Widget::timer(0, "", false, now_ms), None))
    }
}
