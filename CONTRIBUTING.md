# Contributing to Echo Aide

Bug reports, translations, fixes and ideas are all welcome. You can write in English or Ukrainian.

## Reporting a bug

Open an [issue](https://github.com/UncleTioma/echo-aide/issues/new/choose) and say what you did, what you expected and what happened. Add the Echo version (Settings > About) and the Windows version.

The log is `%LOCALAPPDATA%\EchoAide\echo.log`. Read it before you attach it and remove anything private. Never attach `settings.json`, chats or recordings.

Found a security problem? Please follow [SECURITY.md](SECURITY.md) instead of opening an issue.

## Before a big change

Open an issue first and describe the idea. It would be a pity if you spent a weekend on something that does not fit. Small fixes need no question.

## Building

You need Windows 11, Rust 1.90 or newer with the MSVC toolchain, and Git. GNU make is optional: Git Bash can run the targets of the `Makefile`.

```bash
cargo run -p echo-app -- --try
```

`--try` runs your build beside an installed Echo. It leaves the taskbar and the tray alone and does not replace your installation. If the taskbar ever stays hidden after a crash, run `echo-aide.exe --restore`.

To keep your real settings out of it, give the trial a folder of its own:

```powershell
$env:ECHO_HOME = "$env:TEMP\echo-dev"
cargo run -p echo-app -- --try
```

## Where to look

[docs/architecture.md](docs/architecture.md) explains how Echo draws, moves, hides the taskbar and updates itself. The table of crates is in the [README](README.md#development).

Logic that does not need Windows belongs in `echo-core`, with tests. What draws or calls Windows stays thin.

## Checks

```powershell
$env:ECHO_TEST = "1"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`ECHO_TEST=1` keeps the tests away from your clipboard, focus and stored keys. Some of them open windows for a moment, so it is better not to type while they run. GitHub runs the same checks on every pull request.

If you changed how something looks, add a picture to the pull request. You can make one without opening a window:

```powershell
cargo run -p echo-app -- --render chat chat.png light uk
```

## Translations

Every text in the code is English: `tr("Clipboard history")`. The Ukrainian one is in [crates/echo-core/i18n/uk.txt](crates/echo-core/i18n/uk.txt), one line per text: English, a tab, the translation. A better wording is a good first contribution.

There is no third language yet. If you want to add one, open an issue, because it needs a change in the code too.

## Sending a pull request

- One pull request, one subject.
- A bug that can be tested comes with a test that failed before the fix.
- Something users will notice gets a line in `CHANGELOG.md`. Add one to `CHANGELOG.uk.md` if you can write Ukrainian; if not, say so and we will add it.
- Used an AI tool? Fine, as long as you have read and tried the result yourself and can answer questions about it.
- Code from another project needs a licence that allows use under GPL-3.0-only. Name the source in the pull request and in `THIRD_PARTY.md`.

## Licence and sign-off

Echo Aide is licensed under [GPL-3.0-only](LICENSE), and so is every contribution to it. You keep the copyright to what you wrote.

Please sign off your commits with `git commit -s`. The line it adds means that you agree to the [Developer Certificate of Origin](https://developercertificate.org/): you wrote the change, or you have the right to pass it on. The name and email from your Git settings become public with the commit. GitHub can give you a [no-reply address](https://docs.github.com/en/account-and-profile/setting-up-and-managing-your-personal-account-on-github/managing-email-preferences/setting-your-commit-email-address) if you prefer to keep yours private.
