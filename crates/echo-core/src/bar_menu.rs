use crate::i18n::tr;

pub const WIDTH: f32 = 208.0;
/// The music widget's menu has a longer line.
pub const MUSIC_WIDTH: f32 = 272.0;
/// Card padding, including its 1 px border.
pub const PAD: f32 = 7.0;
pub const GAP: f32 = 2.0;
/// 8 px padding around a 13 px text line.
pub const ROW_HEIGHT: f32 = 100.0 / 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMenuAction {
    Widgets,
    Settings,
    TaskManager,
    Quit,
    /// Another program for the music widget.
    ChoosePlayer,
    /// "Hide when nothing is playing", with its state now.
    HideIdleMusic(bool),
    /// Opens the update card.
    Update,
    StartSpeedTest,
    StopSpeedTest,
}

/// Whose menu it is: some widgets put their own lines over the usual ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOf {
    Bar,
    Music,
    SpeedTest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarMenuItem {
    pub label: String,
    pub action: BarMenuAction,
}

pub fn items() -> Vec<BarMenuItem> {
    items_with(tr)
}

/// The menu of the music widget: its own lines over the usual ones.
pub fn music_items(hides_idle: bool) -> Vec<BarMenuItem> {
    let own = [
        ("Choose player…", BarMenuAction::ChoosePlayer),
        ("Hide when nothing is playing", BarMenuAction::HideIdleMusic(hides_idle)),
    ];
    let own = own.map(|(key, action)| BarMenuItem { label: tr(key).to_owned(), action });
    own.into_iter().chain(items()).collect()
}

/// The menu as it opens: with the lines of its widget and the update that waits.
pub fn menu(of: MenuOf, hides_idle: bool, testing: bool, update: bool) -> Vec<BarMenuItem> {
    let update = update.then(|| BarMenuItem { label: tr("Update Echo").to_owned(), action: BarMenuAction::Update });
    let rest = match of {
        MenuOf::Bar => items(),
        MenuOf::Music => music_items(hides_idle),
        MenuOf::SpeedTest => speed_items(testing),
    };
    update.into_iter().chain(rest).collect()
}

/// The menu of the speed test widget.
pub fn speed_items(running: bool) -> Vec<BarMenuItem> {
    let (key, action) = match running {
        false => ("Start test", BarMenuAction::StartSpeedTest),
        true => ("Stop test", BarMenuAction::StopSpeedTest),
    };
    std::iter::once(BarMenuItem { label: tr(key).to_owned(), action }).chain(items()).collect()
}

pub fn items_with<'a>(translate: impl Fn(&'a str) -> &'a str) -> Vec<BarMenuItem> {
    [
        ("Widgets…", BarMenuAction::Widgets),
        ("Settings", BarMenuAction::Settings),
        ("Task Manager", BarMenuAction::TaskManager),
        ("Quit Echo", BarMenuAction::Quit),
    ]
    .into_iter()
    .map(|(key, action)| BarMenuItem { label: translate(key).to_owned(), action })
    .collect()
}

pub fn size(count: usize) -> (f32, f32) {
    let h = 2.0 * PAD + count as f32 * ROW_HEIGHT + count.saturating_sub(1) as f32 * GAP;
    (WIDTH, h)
}

pub fn row_y(index: usize) -> f32 {
    PAD + index as f32 * (ROW_HEIGHT + GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::validate;
    use std::collections::HashMap;

    #[test]
    fn menu_has_four_items_in_expected_order_and_actions() {
        assert_eq!(
            items_with(|k| k),
            vec![
                BarMenuItem { label: "Widgets…".into(), action: BarMenuAction::Widgets },
                BarMenuItem { label: "Settings".into(), action: BarMenuAction::Settings },
                BarMenuItem { label: "Task Manager".into(), action: BarMenuAction::TaskManager },
                BarMenuItem { label: "Quit Echo".into(), action: BarMenuAction::Quit },
            ]
        );
    }

    #[test]
    fn the_music_widget_adds_its_own_lines_to_the_usual_menu() {
        let menu = music_items(true);
        assert_eq!(menu[0].action, BarMenuAction::ChoosePlayer);
        assert_eq!(menu[1].action, BarMenuAction::HideIdleMusic(true));
        assert_eq!(menu[2..], items());
    }

    #[test]
    fn a_waiting_update_comes_first() {
        assert_eq!(menu(MenuOf::Bar, false, false, false), items());
        let with = menu(MenuOf::Music, false, false, true);
        assert_eq!(with[0].action, BarMenuAction::Update);
        assert_eq!(with[1..], music_items(false));
    }

    #[test]
    fn the_speed_test_starts_and_stops_from_its_menu() {
        for (running, action) in [(false, BarMenuAction::StartSpeedTest), (true, BarMenuAction::StopSpeedTest)] {
            let menu = speed_items(running);
            assert_eq!(menu[0].action, action);
            assert_eq!(menu[1..], items());
        }
    }

    #[test]
    fn menu_size_and_row_positions_match_layout() {
        let (w, h) = size(4);
        assert_eq!((w, h.ceil()), (208.0, 154.0));
        for i in 0..4 {
            assert!((row_y(i) - (7.0 + i as f32 * 106.0 / 3.0)).abs() < 0.01);
        }
    }

    #[test]
    fn ukrainian_keys_exist_and_translate_menu_items() {
        let uk = include_str!("../i18n/uk.txt");
        assert!(validate(uk).is_empty(), "uk.txt validation failed");
        let map: HashMap<&str, &str> = uk
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .collect();
        assert_eq!(map.get("Bar menu"), Some(&"Меню панелі"));
        let translated = items_with(|k| map.get(k).copied().unwrap_or(k));
        assert_eq!(
            translated,
            vec![
                BarMenuItem { label: "Віджети…".into(), action: BarMenuAction::Widgets },
                BarMenuItem { label: "Налаштування".into(), action: BarMenuAction::Settings },
                BarMenuItem { label: "Диспетчер завдань".into(), action: BarMenuAction::TaskManager },
                BarMenuItem { label: "Закрити Ехо".into(), action: BarMenuAction::Quit },
            ]
        );
    }
}
