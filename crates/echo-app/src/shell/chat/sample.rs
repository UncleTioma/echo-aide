//! Sample data for the offline renders.

use super::*;

pub fn messages() -> Vec<ChatMessage> {
    let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
    let (q1, a1, q2, a2) = if uk {
        (
            "Як порахувати розмір теки в PowerShell?",
            "## Розмір теки\n\nНайпростіше так:\n\n```powershell\nGet-ChildItem -Recurse | Measure-Object Length -Sum\n```\n\n- **-Recurse** обходить вкладені теки\n- **Sum** дає байти\n\nЩоб отримати гігабайти, поділіть на `1GB`.",
            "Порівняй два способи в таблиці",
            "| Спосіб | Швидкість | Коли брати |\n| --- | --- | --- |\n| Get-ChildItem | середня | скрипти |\n| robocopy /L | висока | великі теки |\n\n> Обидва лише читають, нічого не змінюють.",
        )
    } else {
        (
            "How do I get the size of a folder in PowerShell?",
            "## Folder size\n\nThe shortest way:\n\n```powershell\nGet-ChildItem -Recurse | Measure-Object Length -Sum\n```\n\n- **-Recurse** walks subfolders\n- **Sum** gives bytes\n\nDivide by `1GB` to get gigabytes.",
            "Compare two ways in a table",
            "| Way | Speed | Use for |\n| --- | --- | --- |\n| Get-ChildItem | medium | scripts |\n| robocopy /L | high | large folders |\n\n> Both only read; nothing is changed.",
        )
    };
    [("user", q1), ("assistant", a1), ("user", q2), ("assistant", a2)]
        .into_iter()
        .enumerate()
        .map(|(i, (role, content))| ChatMessage {
            id: format!("m{i}"),
            role: role.into(),
            content: content.into(),
            answered_by: if role == "assistant" { "gemini".into() } else { String::new() },
            created_at: "2026-12-26T21:12:00Z".into(),
            ..Default::default()
        })
        .collect()
}

/// An assistant message that holds a widget.
pub fn widget_message(id: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        role: "assistant".into(),
        kind: "widget".into(),
        created_at: "2026-12-26T21:12:00Z".into(),
        ..Default::default()
    }
}

/// A question with a formatted answer, then `/currency`; the widget's id is "w".
pub fn currency() -> (Vec<ChatMessage>, Widget) {
    use echo_core::widgets::{Load, RateRow, Rates};
    let mut list = messages();
    list.truncate(2);
    list.push(ChatMessage {
        id: "c".into(),
        role: "user".into(),
        content: "/currency".into(),
        created_at: "2026-12-26T21:12:00Z".into(),
        ..Default::default()
    });
    list.push(widget_message("w"));
    let row = |code: &str, value: &str| (code.to_string(), format!("{value} UAH"));
    let item = |code: &str, rate: f64, buy: Option<f64>, sell: Option<f64>| RateRow {
        code: code.to_string(),
        rate,
        quote: "UAH".into(),
        buy,
        sell,
        change_24h: None,
    };
    let widget = Widget::Currency {
        crypto: false,
        query: (1.0, "USD".into(), "UAH".into()),
        state: Load::Ready(Rates {
            headline: "1 USD = 44.8204 UAH".into(),
            note: "NBU / PrivatBank".into(),
            date: "26.12.2026".into(),
            amount: 1.0,
            from: "USD".into(),
            to: "UAH".into(),
            rows: vec![
                row("USD", "44.8204"),
                row("EUR", "47.9354"),
                row("PLN", "10.7892"),
                row("GBP", "57.0877"),
                row("CHF", "51.7975"),
            ],
            items: vec![
                item("USD", 44.8204, Some(44.50), Some(45.10)),
                item("EUR", 47.9354, Some(47.60), Some(48.30)),
                item("PLN", 10.7892, Some(10.60), Some(10.95)),
                item("GBP", 57.0877, None, None),
                item("CHF", 51.7975, None, None),
            ],
        }),
    };
    (list, widget)
}

pub fn headers() -> Vec<ChatSessionHeader> {
    let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
    let titles: [&str; 4] = if uk {
        ["Розмір теки в PowerShell", "План відпустки", "Регулярні вирази", "Рецепт борщу"]
    } else {
        ["Folder size in PowerShell", "Holiday plan", "Regular expressions", "Soup recipe"]
    };
    let days = ["2026-12-26", "2026-12-26", "2026-12-25", "2026-11-02"];
    titles
        .iter()
        .zip(days)
        .enumerate()
        .map(|(i, (title, day))| ChatSessionHeader {
            recording_id: String::new(),
            id: format!("s{i}"),
            title: (*title).into(),
            favorite: i == 1,
            updated_at: format!("{day}T10:00:00Z"),
            msg_count: 4,
        })
        .collect()
}

/// Sample articles in one chat message for `--render chat-news`.
pub fn news() -> Widget {
    use echo_core::widgets::{Load, NewsArticle, NewsData};
    let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
    let article = |source: &str, pub_date: &str, title: &str, description: &str| NewsArticle {
        title: title.into(),
        link: "https://example.com/article".into(),
        source: source.into(),
        pub_date: pub_date.into(),
        description: description.into(),
    };
    let articles = if uk {
        vec![
            article(
                "Щоденний приклад",
                "26.12 11:00",
                "Бібліотечний робот повернув усі прострочені книжки, зокрема й власні",
                "Штраф він сплатив сам: дві батарейки та щире вибачення.",
            ),
            article(
                "Тестовий вісник",
                "26.12 09:40",
                "Розумний чайник уперше визнав, що вода вже кипіла",
                "Розробники обіцяють, що наступна версія помічатиме це ще до свистка.",
            ),
            article(
                "Демогазета",
                "25.12 18:15",
                "Принтер надрукував документ із першої спроби, свідки не вірять",
                "Комісія повторить дослід із кольоровим папером наступного тижня.",
            ),
            article(
                "Щоденний приклад",
                "25.12 13:00",
                "Ранковий будильник попросив ще п'ять хвилин",
                "Власник погодився. Обидва запізнилися.",
            ),
        ]
    } else {
        vec![
            article(
                "Example Daily",
                "26.12 11:00",
                "Library robot returns every overdue book, its own included",
                "It paid the fine itself: two batteries and a sincere apology.",
            ),
            article(
                "Sample Wire",
                "26.12 09:40",
                "Smart kettle admits for the first time that the water had already boiled",
                "Its makers promise that the next version will notice before the whistle.",
            ),
            article(
                "Demo Gazette",
                "25.12 18:15",
                "Printer prints a document at the first attempt, witnesses in doubt",
                "The committee will repeat the experiment with coloured paper next week.",
            ),
            article(
                "Example Daily",
                "25.12 13:00",
                "Morning alarm clock asks for five more minutes",
                "The owner agreed. Both were late.",
            ),
        ]
    };
    Widget::News { topic: "it".into(), state: Load::Ready(NewsData { topic: "it".into(), stale: false, articles }) }
}

/// The widget behind a drawer tab of the render.
pub fn panel(tab: &str) -> Option<Widget> {
    use echo_core::hub::{Day, SkyData};
    use echo_core::widgets::{Load, Weather};
    let uk = echo_core::i18n::language() == echo_core::i18n::Language::Uk;
    let city = if uk { "Київ" } else { "Kyiv" };
    match tab {
        "calculator" => Some(Widget::Calculator { expression: String::new(), result: None }),
        "currency" => Some(currency().1),
        "news" => Some(news()),
        "weather" => Some(Widget::Weather {
            city: Some(city.into()),
            state: Load::Ready(Weather {
                sky: SkyData {
                    daily: [
                        ("2026-12-26", -5.0, 1.0, 3),
                        ("2026-12-27", -4.0, 2.0, 0),
                        ("2026-12-28", -2.0, 3.0, 61),
                        ("2026-12-29", -6.0, 0.0, 71),
                        ("2026-12-30", -7.0, -1.0, 0),
                        ("2026-12-31", -4.0, 1.0, 3),
                        ("2027-01-01", -3.0, 2.0, 71),
                    ]
                    .into_iter()
                    .map(|(date, min, max, code)| Day { date: date.into(), min, max, code })
                    .collect(),
                    ..Default::default()
                },
                hourly: Vec::new(),
                city: city.into(),
                temp: -1.0,
                min: -5.0,
                max: 1.0,
                condition: if uk { "Похмуро" } else { "Overcast" }.into(),
                wind: 6.3,
                humidity: 92,
            }),
        }),
        _ => None,
    }
}
