//! Player chooser for the hub's "Now playing" card: detected players, or any installed app.
use super::*;
use crate::shell::player_picker::{self, PickerEvent};

impl ChatView {
    pub(in crate::shell::chat) fn paint_player_choice(&mut self, ui: &mut Ui<'_, Msg>, bounds: Rect) {
        let _ = player_picker::paint(ui, bounds, &self.hub.player, false, &mut self.hub.player_picker, |ev| match ev {
            PickerEvent::Pick(i) => Msg::HubPlayerPick(i),
            PickerEvent::Nothing => Msg::HubPlayerNothing,
            PickerEvent::Unset | PickerEvent::Close => Msg::HubPlayerClose,
            PickerEvent::Other => Msg::HubPlayerOther,
            PickerEvent::Back => Msg::HubPlayerBack,
        });
    }
}

pub fn sample_chooser(
    hub: &mut State,
    images: &mut HashMap<echo_ui::ImageId, echo_gfx::Image>,
    other: bool,
    missing: bool,
) {
    player_picker::sample(&mut hub.player_picker, images, 0x8400_0000, other, missing);
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{DrawOp, Input, Key, KeyPress, RecordingCanvas, Role, Session, Theme};

    #[test]
    fn player_choice_shows_players_and_other_app_and_is_keyboard_operable() {
        let mut view = ChatView::default();
        let mut images = HashMap::new();
        sample_chooser(&mut view.hub, &mut images, false, true);
        let mut session = Session::<Msg>::new();
        let step = |view: &mut ChatView, session: &mut Session<Msg>, input: Input| {
            let mut canvas = RecordingCanvas::new();
            let events =
                session.run(&mut canvas, &Theme::dark(), 1.0, &input, Rect::new(0.0, 0.0, 480.0, 600.0), |ui| {
                    view.paint_player_choice(ui, Rect::new(0.0, 0.0, 480.0, 600.0))
                });
            (canvas, session.frame().clone(), events)
        };
        let (canvas, frame, _) = step(&mut view, &mut session, Input::default());
        let menu_items: Vec<_> =
            frame.a11y_nodes.iter().filter(|n| n.role == Role::MenuItem).map(|n| n.name.as_str()).collect();
        assert_eq!(menu_items, ["Spotify", "Deezer", "YouTube Music", "VLC media player", tr("Don't open anything")]);
        assert!(frame.hits.iter().any(|h| h.name == tr("Other app…") && h.focusable));
        assert!(canvas.ops.iter().any(|op| matches!(op, DrawOp::Text { text, .. } if text.contains("Spotify"))));

        let other_id = frame.hits.iter().find(|h| h.action == Some(Msg::HubPlayerOther)).unwrap().id;
        session.interaction.set_focus(Some(other_id));
        let (_, _, events) = step(&mut view, &mut session, Input::default().with_key(KeyPress::plain(Key::Enter)));
        assert!(events
            .iter()
            .any(|e| matches!(e, echo_ui::Event::Click { action: Some(Msg::HubPlayerOther), keyboard: true, .. })));

        view.hub.player_picker.other = true;
        view.hub.player_picker.focus = true;
        let _ = step(&mut view, &mut session, Input::default());
        let (_, filtered_frame, _) = step(&mut view, &mut session, Input::default().with_text("note"));
        let filtered_items: Vec<_> =
            filtered_frame.a11y_nodes.iter().filter(|n| n.role == Role::MenuItem).map(|n| n.name.as_str()).collect();
        assert_eq!(filtered_items, ["Notepad"]);
    }

    #[test]
    fn music_card_shows_saved_player_and_change_control_whether_playing_or_idle() {
        let mut view = ChatView::default();
        let mut images = HashMap::new();
        sample_chooser(&mut view.hub, &mut images, false, false);
        view.hub.player_picker.open = false;
        view.hub.cards = vec![Card { id: "music".into(), size: Size::Small }];
        let live = HashMap::new();
        let data = ChatData {
            messages: vec![],
            headers: &[],
            current: "fixture",
            revision: 0,
            streaming: false,
            can_continue: false,
            provider: "",
            model: String::new(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &live,
        };
        let paint = |view: &mut ChatView| {
            let mut canvas = RecordingCanvas::new();
            let mut session = Session::<Msg>::new();
            session.run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), Rect::new(0.0, 0.0, 980.0, 698.0), |ui| {
                view.view(ui, &data);
            });
            (canvas, session.frame().clone())
        };

        let (_, frame) = paint(&mut view);
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::HubChoosePlayer) && h.focusable));
        let card = frame.hits.iter().find(|h| h.action == Some(Msg::HubOpen("music"))).expect("music card");
        assert_eq!(card.name, tr("Open player"));
        assert_eq!(card.tooltip.as_deref(), Some(tr("Choose a music player")));

        view.hub.player = hub::PlayerChoice::Nothing;
        let (_, frame) = paint(&mut view);
        let card = frame.hits.iter().find(|h| h.action == Some(Msg::HubOpen("music"))).expect("music card");
        assert_eq!(card.name, tr("Don't open anything"));
        assert_eq!(card.tooltip, None);

        let spotify = view.hub.player_picker.found.as_ref().unwrap()[0].clone();
        let icon_id = view.hub.player_picker.icons[&spotify.target];
        view.hub.player_icon = Some(icon_id);
        view.hub.player = hub::PlayerChoice::App(spotify);
        let (canvas, frame) = paint(&mut view);
        let card = frame.hits.iter().find(|h| h.action == Some(Msg::HubOpen("music"))).expect("music card");
        assert_eq!(card.name, "Open Spotify");
        assert_eq!(card.tooltip.as_deref(), Some("Open Spotify"));
        assert!(canvas.ops.iter().any(|op| matches!(op, DrawOp::Image { id, .. } if *id == icon_id)));

        view.hub.music = Some(crate::shell::actions_view::MusicView {
            title: "Night Walk".into(),
            artist: "Echo Ensemble".into(),
            playing: true,
            can_play_pause: true,
            can_prev: true,
            can_next: true,
            cover: None,
            progress: None,
            duration_ms: 0,
            can_seek: false,
        });
        view.hub.external.insert(
            "music",
            Content { rows: vec![("Night Walk".into(), "Echo Ensemble".into())], ..Content::default() },
        );
        let (_, frame) = paint(&mut view);
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::HubChoosePlayer) && h.focusable));
        let card = frame.hits.iter().find(|h| h.action == Some(Msg::HubOpen("music"))).expect("music card");
        assert_eq!(card.name, "Open Spotify");
        assert_eq!(card.tooltip.as_deref(), Some("Open Spotify"));

        for choice in [hub::PlayerChoice::Unset, hub::PlayerChoice::Nothing] {
            view.hub.player = choice;
            let (_, frame) = paint(&mut view);
            let card = frame.hits.iter().find(|h| h.action == Some(Msg::HubOpen("music"))).expect("music card");
            assert_eq!(card.name, tr("Show player window"));
            assert_eq!(card.tooltip.as_deref(), Some(tr("Show player window")));
        }
    }
}
