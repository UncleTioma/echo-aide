"""Makes crates/echo-voice/assets/stt_primer_uk.wav: Piper speech as mono 16 kHz PCM16 with clean ends.

    python scripts/stt-primer.py <piper.exe> <voice.onnx> <speaker id> <out.wav>

Piper's noise is off, so the same voice gives the same file. Needs numpy.
"""
import os, subprocess, sys, tempfile, wave
import numpy as np

TEXT = "Привіт, Ехо! Ось моя команда українською."  # PRIMER_TEXT in src/stt/primer.rs
RATE = 16000
SPEECH_RMS = 0.143  # as loud as the recording it replaced
FRAME, THRESHOLD = 160, 0.006
PAD = 0.1  # seconds of silence at each end

piper, model, speaker, out = sys.argv[1:]
raw = os.path.join(tempfile.mkdtemp(), "raw.wav")
subprocess.run([piper, "-q", "--model", model, "--speaker", speaker, "--noise_scale", "0", "--noise_w", "0",
                "--output_file", raw], input=(TEXT + "\n").encode("utf-8"), check=True)
with wave.open(raw) as w:
    rate = w.getframerate()
    x = np.frombuffer(w.readframes(w.getnframes()), "<i2") / 32768

if rate != RATE:  # band-limited, through the spectrum
    padded = np.concatenate([x, np.zeros(rate // 4)])
    size = round(len(padded) * RATE / rate)
    keep = round(len(x) * RATE / rate)
    x = np.fft.irfft(np.fft.rfft(padded)[:size // 2 + 1], size)[:keep] * size / len(padded)


def loudness(samples, frame):
    return np.sqrt((samples[:len(samples) // frame * frame].reshape(-1, frame) ** 2).mean(1))


loud = np.where(loudness(x, FRAME) >= THRESHOLD)[0]
x = x[loud[0] * FRAME:(loud[-1] + 1) * FRAME]
level = loudness(x, 480)
x = x * SPEECH_RMS / np.sqrt((level[level >= THRESHOLD] ** 2).mean())
fade = np.linspace(0, 1, 80)
x[:80] *= fade
x[-80:] *= fade[::-1]
pad = np.zeros(int(RATE * PAD))
x = np.concatenate([pad, x, pad])
with wave.open(out, "wb") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(RATE)
    w.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())
print(f"{len(x) / RATE:.2f} s, peak {abs(x).max():.2f}")
