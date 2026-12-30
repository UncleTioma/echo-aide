# Echo Aide

Native Windows 11 voice/text assistant and taskbar replacement in Rust. No browser engine.
UI languages: English (default, the key of every string) and Ukrainian.

Read `docs/architecture.md` for the parts you touch. For people: `CONTRIBUTING.md`.

## Layout
```
crates/echo-motion    springs; no dependencies
crates/echo-gfx       compositor, D3D11/D2D/DirectWrite, surfaces, glass, render-to-PNG
crates/echo-ui        immediate-mode Ui, controls, themes, focus, UIA
crates/echo-core      logic without Windows (no `windows` dependency), fully unit-tested
crates/echo-platform  Win32/WinRT services; draws nothing
crates/echo-brain     HTTP/SSE, AI providers, router
crates/echo-voice     audio capture, VAD, STT/TTS sidecars, recorder
crates/echo-docs      PDF/DOCX/XLSX parsing, export
crates/echo-app       the `echo-aide.exe` binary
```
`echo-core` knows no Windows; `echo-platform` draws nothing; `echo-gfx` knows nothing about Echo.
`unsafe` only in `echo-gfx`, `echo-platform`, the WASAPI code of `echo-voice` (`capture/`, `playback.rs`, `devices.rs`) and window files of `echo-app`, next to the call that needs it, with a `// SAFETY:` line.

## Checks
```
cargo build -p <crate> --profile fast
cargo test -p <crate>
cargo clippy -p <crate> --all-targets -- -D warnings
```
- Set `ECHO_TEST=1` when you run the tests or the program: no focus, no clipboard, no stored keys. Some tests still open windows.
- Format before you commit: `cargo fmt --all`. CI checks it.
- Look at a changed view without opening it: `echo-aide --render <view> out.png [light] [uk] [scale=1.5]`.

## Branches
`main` holds releases only. Start a task from `dev` (`git worktree add -b task/<name> <folder> dev`) and merge it back into `dev`. What users see goes under `[Unreleased]` in the changelogs. See `docs/release.md`.

## Rules
- Code from other projects only if its licence allows use under GPL-3.0-only; name it in `THIRD_PARTY.md`.
- A new dependency needs a reason, and a line in `THIRD_PARTY.md` and `THIRD_PARTY_LICENSES.txt`. Never change the `windows` version in passing.
- Never read or print the user's real settings, keys, chats, recordings or clipboard. Tests use made-up data.
- What the user sees goes into both changelogs (`CHANGELOG.md`, `CHANGELOG.uk.md`).

## Style
- Comments in English, short, say why not what. Interface texts through `tr("English text")`, the Ukrainian one in `crates/echo-core/i18n/uk.txt`.
- Logic that can be decided without Windows goes to `echo-core` with tests. A bug that can be tested gets a test that failed before the fix.
- Nothing runs when nothing happens: no busy loops, no timers while nothing is visible.
- Errors: `windows::core::Result` inside platform/gfx; no `unwrap()` on anything that can fail at runtime outside tests.
