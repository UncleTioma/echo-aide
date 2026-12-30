//! Speaks a text with the installed piper: `cargo run -p echo-voice --example speak -- <data dir> "text"`.
//! Press Enter to cut it off.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;

    use echo_voice::recorder::RecordingActivity;
    use echo_voice::tts::{sink::PlayerSink, PiperConfig, PiperSynth, Speaker, VoicePaths};

    let mut args = std::env::args().skip(1);
    let (Some(data), Some(text)) = (args.next(), args.next()) else {
        return Err("usage: speak <data dir> <text> [voice id]".into());
    };
    let path = std::env::var_os("PATH");
    let paths = VoicePaths { data_dir: data.into(), path_env: path.as_deref(), ..VoicePaths::default() };
    let cfg = PiperConfig::new(paths.find_piper()?, paths.find_model(&args.next().unwrap_or_default())?, 1.0);
    let synth = Arc::new(PiperSynth::new(cfg)?);
    let speaker = Speaker::new(synth, PlayerSink::new()?, RecordingActivity::default(), |e| println!("{e:?}"))?;
    speaker.speak(&text)?;
    std::io::stdin().read_line(&mut String::new())?;
    speaker.stop();
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
