//! Offline pictures of the music widget: `--render bar-music` (the widget in every state on a flat
//! and an upright bar), `bar-music-menu` and `popup-player`, `-none`, `-nothing`, `-gone`, `-apps`.

use std::path::Path;

use echo_core::bar_menu::MenuOf;
use echo_core::hub::PlayerChoice;
use echo_core::i18n::tr_args;
use echo_core::music_player::set_hides_idle;
use echo_ui::{Input, Rect, Session, Theme};

use super::canvas::PainterCanvas;
use super::music_player::sample;
use super::popups::PlayerMsg;
use super::view::{self, BarData, Msg, PanelKind};

const LAYOUT: &str = r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[
{"id":"music","type":"widget","variant":"full","at":0},{"id":"start","type":"widget"},
{"id":"filesearch","type":"widget"},{"id":"echo","type":"widget","at":0.6},
{"id":"password","type":"widget"},{"id":"clock","type":"widget","variant":"digital"}]}}"#;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Show {
    NoChoice,
    Chosen,
    Opening,
    Playing,
    Hidden,
    /// "Don't open anything".
    Nothing,
}

/// Fills `data` for a popup of this module; `None` for other views.
pub fn panel(view: &str, data: &mut BarData) -> Option<PanelKind> {
    if view == "bar-music-menu" {
        set_hides_idle(&mut data.layout, true);
        return Some(PanelKind::BarMenu(MenuOf::Music, false));
    }
    let show = view.strip_prefix("popup-player")?;
    let card = &mut data.actions.player;
    sample(card, &mut data.images, show != "-first");
    match show {
        "" | "-first" => {}
        "-none" => (card.found, card.choice) = (Some(Vec::new()), PlayerChoice::Unset),
        "-nothing" => card.choice = PlayerChoice::Nothing,
        "-gone" => {
            card.note = tr_args("{name} is no longer on this PC", &[("name", "Spotify")]);
            card.found.iter_mut().for_each(|f| drop(f.remove(0)));
        }
        "-apps" => card.apply(PlayerMsg::Other),
        _ => return None,
    }
    Some(PanelKind::Player)
}

fn fill(data: &mut BarData, show: Show) {
    data.layout = echo_core::settings::import::parse(LAYOUT).settings.bar_layout;
    data.actions = Default::default();
    if show == Show::Playing {
        super::actions_view::sample(data);
    }
    let card = &mut data.actions.player;
    sample(card, &mut data.images, matches!(show, Show::Chosen | Show::Opening | Show::Playing));
    if show == Show::Nothing {
        card.choice = PlayerChoice::Nothing;
    }
    card.starting = show == Show::Opening;
    set_hides_idle(&mut data.layout, show == Show::Hidden);
}

pub fn bars(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    const LONG: f32 = 900.0;
    const THICK: f32 = 64.0;
    const STEP: f32 = 76.0;
    let shows = [Show::NoChoice, Show::Chosen, Show::Opening, Show::Playing, Show::Hidden, Show::Nothing];
    data.clock = "21:14".into();
    let (w, h) = (LONG + shows.len() as f32 * STEP + 24.0, 480.0);
    let bytes = echo_gfx::render_png(w, h, scale, Some(echo_gfx::Color::rgba(0.1, 0.1, 0.11, 1.0)), |p| {
        for vertical in [false, true] {
            for (n, show) in shows.into_iter().enumerate() {
                let off = 8.0 + n as f32 * STEP;
                let strip = if vertical {
                    Rect::new(LONG + 16.0 + off, 8.0, THICK, h - 16.0)
                } else {
                    Rect::new(8.0, off, LONG, THICK)
                };
                fill(&mut data, show);
                let mut canvas = PainterCanvas::new(p).with_images(&data.images);
                {
                    use echo_ui::Canvas;
                    canvas.fill_rrect(strip, 12.0, theme.bar_bg);
                }
                Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], strip, |ui| {
                    view::bar(ui, &data, vertical, 0.0, 0.0);
                });
                canvas.error.map_or(Ok(()), Err)?;
            }
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::bar_menu::BarMenuAction;
    use echo_ui::RecordingCanvas;

    fn frame(bounds: Rect, draw: impl FnMut(&mut echo_ui::Ui<Msg>)) -> echo_ui::Frame<Msg> {
        let mut session = Session::new();
        session.paint(&mut RecordingCanvas::new(), &Theme::dark(), 1.0, &Input::default(), &[], bounds, draw);
        session.frame().clone()
    }

    /// The music widget's place, name, tooltip and action.
    fn widget(data: &BarData, vertical: bool) -> Option<(Rect, String, Option<String>, Option<Msg>)> {
        let bounds = if vertical { Rect::new(0.0, 0.0, 64.0, 900.0) } else { Rect::new(0.0, 0.0, 900.0, 64.0) };
        let f = frame(bounds, |ui| {
            view::bar(ui, data, vertical, 0.0, 0.0);
        });
        let at = data.actions.music_at.get()?;
        let hit = f
            .hits
            .iter()
            .find(|h| h.rect == at && h.action.is_some())
            .or_else(|| f.hits.iter().find(|h| h.rect.intersect(&at) == h.rect && h.action.is_some()))?;
        Some((at, hit.name.clone(), hit.tooltip.clone(), hit.action.clone()))
    }

    #[test]
    fn the_idle_widget_is_one_named_button_on_any_bar() {
        let mut data = BarData::default();
        for vertical in [false, true] {
            let cases = [
                (Show::NoChoice, "Choose a music player", Msg::Open(PanelKind::Player)),
                (Show::Chosen, "Open Spotify", Msg::Player(PlayerMsg::Open)),
                (Show::Opening, "Opening Spotify…", Msg::Player(PlayerMsg::Open)),
            ];
            for (show, name, action) in cases {
                fill(&mut data, show);
                let (at, got, tip, sent) = widget(&data, vertical).expect("drawn");
                assert_eq!(if vertical { at.h } else { at.w }, 36.0, "{show:?}");
                assert_eq!((got.as_str(), tip.as_deref(), sent), (name, Some(name), Some(action)));
            }
        }
        // Chosen player shows the plain music note on the bar, never the player's own icon.
        fill(&mut data, Show::Chosen);
        let bounds = Rect::new(0.0, 0.0, 900.0, 64.0);
        let mut canvas = RecordingCanvas::new();
        Session::new().paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            view::bar(ui, &data, false, 0.0, 0.0);
        });
        assert!(!canvas.ops.iter().any(|op| matches!(op, echo_ui::DrawOp::Image { .. })));

        fill(&mut data, Show::Playing);
        assert_eq!(widget(&data, false).unwrap().0.w, 273.0);
        let playing_action = Msg::Action(super::super::actions_view::ActionMsg::ActivatePlayer);
        for vertical in [false, true] {
            let f = frame(
                if vertical { Rect::new(0.0, 0.0, 64.0, 900.0) } else { Rect::new(0.0, 0.0, 900.0, 64.0) },
                |ui| {
                    view::bar(ui, &data, vertical, 0.0, 0.0);
                },
            );
            let h = f.hits.iter().find(|h| h.action.as_ref() == Some(&playing_action)).expect("player hit");
            assert_eq!(h.name, "Open Spotify");
            assert_eq!(h.tooltip.as_deref(), Some("Paper Lighthouse · Open Spotify"));
        }
        data.actions.player.choice = PlayerChoice::Nothing;
        for vertical in [false, true] {
            let f = frame(
                if vertical { Rect::new(0.0, 0.0, 64.0, 900.0) } else { Rect::new(0.0, 0.0, 900.0, 64.0) },
                |ui| {
                    view::bar(ui, &data, vertical, 0.0, 0.0);
                },
            );
            let h = f.hits.iter().find(|h| h.action.as_ref() == Some(&playing_action)).expect("player hit");
            assert_eq!(h.name, "Show player window");
            assert_eq!(h.tooltip.as_deref(), Some("Paper Lighthouse · Show player window"));
        }
    }

    #[test]
    fn a_widget_that_opens_nothing_is_only_named() {
        let mut data = BarData::default();
        fill(&mut data, Show::Nothing);
        for bounds in [Rect::new(0.0, 0.0, 900.0, 64.0), Rect::new(0.0, 0.0, 64.0, 900.0)] {
            let f = frame(bounds, |ui| {
                view::bar(ui, &data, bounds.h > bounds.w, 0.0, 0.0);
            });
            let at = data.actions.music_at.get().expect("drawn, so a right click finds it");
            let hits: Vec<_> = f.hits.iter().filter(|h| h.rect.intersect(&at) == h.rect).collect();
            assert_eq!(hits.len(), 1);
            assert_eq!((hits[0].name.as_str(), hits[0].tooltip.as_deref()), ("Music", Some("Music")));
            assert!(hits[0].action.is_none() && !hits[0].focusable);
        }
    }

    #[test]
    fn a_hidden_widget_shows_again_for_music_and_for_editing() {
        let mut data = BarData::default();
        fill(&mut data, Show::Hidden);
        assert!(widget(&data, false).is_none() && widget(&data, true).is_none());
        data.edit = Some(Default::default());
        assert_eq!(widget(&data, false).unwrap().0.w, 36.0);
        data.edit = None;
        fill(&mut data, Show::Playing);
        set_hides_idle(&mut data.layout, true);
        assert_eq!(widget(&data, false).unwrap().0.w, 273.0);
    }

    #[test]
    fn the_menu_of_the_widget_shows_the_option_as_a_check() {
        let mut data = BarData::default();
        let kind = panel("bar-music-menu", &mut data).unwrap();
        let (w, h) = view::bar_menu_size(MenuOf::Music, false);
        let f = frame(Rect::new(0.0, 0.0, w as f32, h as f32), |ui| view::panel(ui, &data, kind));
        let rows: Vec<_> = f.a11y_nodes.iter().filter(|n| n.role == echo_ui::Role::MenuItem).collect();
        assert_eq!(rows.len(), 6);
        assert_eq!((rows[0].name.as_str(), rows[0].checked), ("Choose player…", None));
        assert_eq!((rows[1].name.as_str(), rows[1].checked), ("Hide when nothing is playing", Some(true)));
        assert!(f.hits.iter().any(|h| h.action == Some(Msg::BarMenu(BarMenuAction::HideIdleMusic(true)))));
        let last = f.hits.iter().rfind(|h| h.action.is_some()).unwrap().rect;
        assert!(last.bottom() <= h as f32);
    }
}
