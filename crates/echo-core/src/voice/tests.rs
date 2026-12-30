use super::*;

fn s(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

/// A session driven into `phase` at time 0.
fn at(phase: Phase) -> Session {
    let mut v = Session::default();
    v.handle(Input::Toggle, s(0));
    if phase == Phase::Listening {
        return v;
    }
    v.handle(Input::Captured { turn: 1, has_speech: true }, s(0));
    if phase == Phase::Transcribing {
        return v;
    }
    v.handle(Input::Transcribed { turn: 1, result: Ok("яка погода".into()) }, s(0));
    if phase == Phase::Thinking {
        return v;
    }
    v.handle(Input::Replied { turn: 1, speak: Some("Sunny".into()) }, s(0));
    assert_eq!(v.phase(), phase);
    v
}

#[test]
fn a_full_turn() {
    let mut v = Session::default();
    assert_eq!(v.view(), None);
    assert_eq!(v.deadline(), None, "idle wakes nothing");
    assert_eq!(v.handle(Input::Toggle, s(1)), [Command::Dismiss, Command::StartCapture { turn: 1 }]);
    assert!(v.handle(Input::Level { turn: 1, level: 3.0 }, s(1)).is_empty());
    assert_eq!(v.view().unwrap().level, 1.0);
    assert_eq!(
        v.handle(Input::Captured { turn: 1, has_speech: true }, s(2)),
        [Command::StopCapture, Command::Transcribe { turn: 1 }]
    );
    assert_eq!(v.phase(), Phase::Transcribing);
    assert_eq!(
        v.handle(Input::Transcribed { turn: 1, result: Ok(" open notepad ".into()) }, s(3)),
        [Command::Ask { turn: 1, text: "open notepad".into() }]
    );
    assert_eq!(v.view().unwrap().text, "open notepad");
    assert_eq!(
        v.handle(Input::Replied { turn: 1, speak: Some("Done".into()) }, s(4)),
        [Command::Speak { turn: 1, text: "Done".into() }]
    );
    assert_eq!(v.phase(), Phase::Speaking);
    assert!(v.handle(Input::SpeechEnded { turn: 1 }, s(5)).is_empty());
    assert_eq!(v.phase(), Phase::Idle);
    assert_eq!(v.view(), None);
}

#[test]
fn silence_and_empty_text_end_quietly() {
    let mut v = at(Phase::Listening);
    assert_eq!(v.handle(Input::Captured { turn: 1, has_speech: false }, s(4)), [Command::StopCapture]);
    assert_eq!(v.phase(), Phase::Idle);
    let mut v = at(Phase::Transcribing);
    assert!(v.handle(Input::Transcribed { turn: 1, result: Ok("  ".into()) }, s(4)).is_empty());
    assert_eq!(v.phase(), Phase::Idle);
    let mut v = at(Phase::Thinking);
    assert!(v.handle(Input::Replied { turn: 1, speak: None }, s(4)).is_empty());
    assert_eq!(v.phase(), Phase::Idle);
}

#[test]
fn esc_cancels_every_phase() {
    for (phase, commands) in [
        (Phase::Listening, vec![Command::StopCapture]),
        (Phase::Transcribing, vec![Command::CancelTranscribe]),
        (Phase::Thinking, vec![Command::Dismiss]),
        (Phase::Speaking, vec![Command::StopSpeech, Command::Dismiss]),
    ] {
        let mut v = at(phase);
        assert_eq!(v.handle(Input::Cancel, s(1)), commands, "{phase:?}");
        assert_eq!(v.phase(), Phase::Idle);
    }
}

#[test]
fn a_second_press_cancels_but_interrupts_speech() {
    for phase in [Phase::Listening, Phase::Transcribing, Phase::Thinking] {
        let mut v = at(phase);
        v.handle(Input::Toggle, s(1));
        assert_eq!(v.phase(), Phase::Idle, "{phase:?}");
    }
    let mut v = at(Phase::Speaking);
    assert_eq!(
        v.handle(Input::Toggle, s(1)),
        [Command::StopSpeech, Command::Dismiss, Command::StartCapture { turn: 2 }]
    );
    // The end of the cut speech does not end the new turn.
    assert!(v.handle(Input::SpeechEnded { turn: 1 }, s(1)).is_empty());
    assert_eq!(v.phase(), Phase::Listening);
}

#[test]
fn late_events_of_a_cancelled_turn_are_ignored() {
    let mut v = at(Phase::Transcribing);
    v.handle(Input::Cancel, s(1));
    v.handle(Input::Toggle, s(2));
    v.handle(Input::Captured { turn: 3, has_speech: true }, s(3));
    assert!(v.handle(Input::Transcribed { turn: 1, result: Ok("old".into()) }, s(3)).is_empty());
    assert_eq!(v.phase(), Phase::Transcribing);
    assert!(v.handle(Input::Replied { turn: 3, speak: Some("x".into()) }, s(3)).is_empty());
}

#[test]
fn failures_show_and_then_go_away() {
    let mut v = at(Phase::Listening);
    v.handle(Input::CaptureFailed { turn: 1, message: "no microphone".into() }, s(1));
    assert_eq!(v.view().unwrap(), View { phase: Phase::Failed, level: 0.0, text: "no microphone".into() });
    assert!(v.handle(Input::Tick, s(5)).is_empty());
    assert_eq!(v.phase(), Phase::Failed);
    v.handle(Input::Tick, s(1) + ERROR_FOR);
    assert_eq!(v.phase(), Phase::Idle);

    let mut v = at(Phase::Transcribing);
    v.handle(Input::Transcribed { turn: 1, result: Err("engine broke".into()) }, s(1));
    assert_eq!(v.phase(), Phase::Failed);
    assert_eq!(v.handle(Input::Toggle, s(2))[1], Command::StartCapture { turn: 2 });
}

#[test]
fn every_phase_times_out() {
    for (phase, limit, commands, end) in [
        (Phase::Listening, LISTEN_TIMEOUT, vec![Command::StopCapture], Phase::Failed),
        (Phase::Transcribing, TRANSCRIBE_TIMEOUT, vec![Command::CancelTranscribe], Phase::Failed),
        (Phase::Thinking, THINK_TIMEOUT, vec![Command::Dismiss], Phase::Failed),
        (Phase::Speaking, SPEAK_TIMEOUT, vec![Command::StopSpeech], Phase::Idle),
    ] {
        let mut v = at(phase);
        assert_eq!(v.deadline(), Some(limit), "{phase:?}");
        assert!(v.handle(Input::Tick, limit - Duration::from_millis(1)).is_empty());
        assert_eq!(v.phase(), phase);
        assert_eq!(v.handle(Input::Tick, limit), commands, "{phase:?}");
        assert_eq!(v.phase(), end);
    }
}

#[test]
fn speak_replies_setting() {
    let long = "a".repeat(33);
    assert!(should_speak("short", ReplyKind::Text, "Готово", 32));
    assert!(should_speak("short", ReplyKind::Widget, "Timer", 32));
    assert!(!should_speak("short", ReplyKind::Text, &long, 32));
    assert!(!should_speak("short", ReplyKind::Text, &long, 0), "0 means 32");
    assert!(should_speak("short", ReplyKind::Text, &"ї".repeat(32), 32), "characters, not bytes");
    assert!(!should_speak("short", ReplyKind::Action, "ok", 32));
    assert!(!should_speak("short", ReplyKind::Cancelled, "ok", 32));
    assert!(should_speak("always", ReplyKind::Action, &long, 32));
    assert!(!should_speak("always", ReplyKind::Text, "  ", 32));
    assert!(!should_speak("never", ReplyKind::Text, "ok", 32));
}

#[test]
fn the_microphone_index_becomes_an_id_once() {
    let ids = ["a".to_string(), "b".to_string()];
    let mut set = Settings::default();
    assert!(!migrate_microphone(&mut set, &ids), "auto stays auto");
    set.input_device_id = 1;
    assert!(migrate_microphone(&mut set, &ids));
    assert_eq!((set.input_device.as_str(), set.input_device_id), ("b", -1));
    assert!(!migrate_microphone(&mut set, &ids));
    let mut set = Settings { input_device_id: 5, ..Settings::default() };
    assert!(!migrate_microphone(&mut set, &ids));
    assert_eq!((set.input_device.as_str(), set.input_device_id), ("", 5));
}

#[test]
fn microphone_choice_resolves_and_falls_back_when_saved_is_gone() {
    let devices = vec![
        MicDevice { id: "mic-1".into(), name: "Built-in Mic".into(), is_default: false },
        MicDevice { id: "mic-2".into(), name: "USB Headset".into(), is_default: true },
    ];

    let auto = resolve_mic_choice(&devices, "", -1);
    assert_eq!(auto.endpoint_id, None);
    assert_eq!(auto.active_name, "USB Headset");
    assert!(!auto.fell_back_to_default);
    assert_eq!(auto.fallback_note, None);

    let chosen = resolve_mic_choice(&devices, "mic-1", -1);
    assert_eq!(chosen.endpoint_id.as_deref(), Some("mic-1"));
    assert_eq!(chosen.active_name, "Built-in Mic");
    assert!(!chosen.fell_back_to_default);
    assert_eq!(chosen.fallback_note, None);

    let missing = resolve_mic_choice(&devices, "unplugged-id", -1);
    assert_eq!(missing.endpoint_id, None);
    assert_eq!(missing.active_name, "USB Headset");
    assert!(missing.fell_back_to_default);
    assert!(missing.fallback_note.is_some());

    let legacy_ok = resolve_mic_choice(&devices, "", 0);
    assert_eq!(legacy_ok.endpoint_id.as_deref(), Some("mic-1"));
    assert!(!legacy_ok.fell_back_to_default);

    let legacy_missing = resolve_mic_choice(&devices, "", 5);
    assert_eq!(legacy_missing.endpoint_id, None);
    assert_eq!(legacy_missing.active_name, "USB Headset");
    assert!(legacy_missing.fell_back_to_default);
    assert!(legacy_missing.fallback_note.is_some());

    let empty = resolve_mic_choice(&[], "unplugged-id", -1);
    assert_eq!(empty.endpoint_id, None);
    assert!(empty.fell_back_to_default);
    assert!(empty.fallback_note.is_some());
}

#[test]
fn microphone_picker_puts_default_first_and_marks_missing_device() {
    let devices = vec![
        MicDevice { id: "a".into(), name: "Desk Mic".into(), is_default: true },
        MicDevice { id: "b".into(), name: "Headset".into(), is_default: false },
    ];

    let normal = mic_picker_choices(&devices, "b");
    assert_eq!(normal[0], (String::new(), "Same as Windows (auto)".into()));
    assert_eq!(normal[1], ("a".into(), "Desk Mic".into()));
    assert_eq!(normal[2], ("b".into(), "Headset".into()));
    assert_eq!(normal.len(), 3);

    let missing = mic_picker_choices(&devices, "gone");
    assert_eq!(missing.len(), 4);
    assert_eq!(missing[3], ("gone".into(), "Not connected".into()));
}
