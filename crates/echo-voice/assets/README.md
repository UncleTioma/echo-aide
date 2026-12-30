# Sounds built into Echo

`stt_primer_uk.wav`: "Привіт, Ехо! Ось моя команда українською." (`PRIMER_TEXT` in `src/stt/primer.rs`), mono 16 kHz PCM16. It is put before short Ukrainian commands so that Parakeet answers in Ukrainian, and its words are cut off the answer.

- Synthesized with Piper 2023.11.14-2, nobody was recorded for it.
- Voice: `uk_UA-ukrainian_tts-medium` from <https://huggingface.co/rhasspy/piper-voices>, speaker 2 (`tetiana`).
- Licence of the voice's dataset, by its MODEL_CARD: CC0.
  The dataset list the card links to (OHF-Voice/voice-datasets, CC0) has no Ukrainian entry today. The speaker names are those of egorsmkv/ukrainian-tts-datasets, which is Apache-2.0.
- Made with (the same input gives the same file):

```
python scripts/stt-primer.py piper.exe uk_UA-ukrainian_tts-medium.onnx 2 crates/echo-voice/assets/stt_primer_uk.wav
```

A new one has to be compared with this one first: `cargo run -p echo-voice --example stt_files` recognises files the way Echo does, with any primer.

`bloop.wav`: the cue that Echo listens. A computed 900 Hz tone that fades out in 80 ms, mono 16 kHz PCM16; nothing was recorded or taken from elsewhere.
