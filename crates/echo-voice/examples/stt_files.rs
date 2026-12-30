//! Recognises WAV files (mono 16 kHz) with the installed Parakeet exactly as a spoken command:
//! `cargo run -p echo-voice --example stt_files -- <models dir> <primer> <file>...`
//! `<primer>` is `none`, `shipped` or a WAV to try instead of `assets/stt_primer_uk.wav`.
//! Prints `<file>\t<milliseconds>\t<text>`.

use std::error::Error;
use std::path::Path;
use std::time::Instant;

use echo_voice::stt::primer::{decode_wav_mono_16k, EMBEDDED_PRIMER_UK};
use echo_voice::stt::{resolve_stt_engine_with_options, CancelToken, SttEngine, SttResolveOptions};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(models), Some(primer)) = (args.next(), args.next()) else {
        return Err("usage: stt_files <models dir> <none | shipped | primer.wav> <file>...".into());
    };
    let wav = match primer.as_str() {
        "none" | "shipped" => EMBEDDED_PRIMER_UK.to_vec(),
        file => std::fs::read(file)?,
    };
    decode_wav_mono_16k(&wav)?;
    let path = std::env::var_os("PATH");
    let options = SttResolveOptions {
        path_env: path.as_deref(),
        primer_env: (primer == "none").then_some("off"),
        embedded_primer_wav: Some(&wav),
        use_gpu: echo_voice::stt::choice::has_nvidia_gpu(),
        ..SttResolveOptions::default()
    };
    let engine = resolve_stt_engine_with_options(Path::new(&models), "uk", "parakeet", options);
    for file in args {
        let pcm = decode_wav_mono_16k(&std::fs::read(&file)?)?;
        let started = Instant::now();
        let text = engine.transcribe(&pcm, &CancelToken::new())?;
        println!("{file}\t{}\t{text}", started.elapsed().as_millis());
    }
    Ok(())
}
