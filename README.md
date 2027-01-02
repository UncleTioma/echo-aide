<p align="center"><img src="docs/images/logo.png" width="96" alt=""></p>
<h1 align="center">Echo Aide</h1>
<p align="center">A taskbar, a search and an AI assistant for Windows 11 in one small native program.</p>
<p align="center">
  <a href="https://github.com/UncleTioma/echo-aide/releases/latest"><b>Download</b></a> ·
  <a href="docs/guide.md">Guide</a> ·
  <a href="CHANGELOG.md">What's new</a> ·
  <a href="README.uk.md">Українською</a>
</p>

![A pointer clicks the bar: search, a spoken question, chat, timer, weather, clipboard history, quick settings and three themes](docs/images/demo.webp)

Echo can stand in for the Windows taskbar, or stay out of sight until you press `Alt+Space`. You type or talk; it answers, finds files, starts programs, records meetings and remembers what you copied.

- **Free and open source.** No account, no ads, no statistics.
- **Small.** One file of about 15 MB, written in Rust, with no browser inside. With the bar on it took about 60 MB of private memory on the PC we measured.
- **Useful without AI.** The bar, search, clipboard history, widgets and commands need no key and no sign-in. AI is there when you want it, in the cloud or on your own PC.
- **English and Ukrainian,** in the windows, the commands and the voice.

**On this page:** [Install](#install) · [First five minutes](#first-five-minutes) · [Everything it can do](#everything-it-can-do) · [Choosing an AI](#choosing-an-ai) · [Shortcuts](#shortcuts) · [Privacy](#privacy) · [Questions](#questions) · [Development](#development)

## Install

You need Windows 11, 64-bit.

1. Download `echo-aide_v….exe` from the [latest release](https://github.com/UncleTioma/echo-aide/releases/latest) and run it. Administrator rights are not needed.
2. Windows may say that it protected your PC, because the file is not signed with a paid certificate yet. Press **More info**, then **Run anyway**. To be sure the file is the right one, compare its SHA-256 with `SHA256SUMS` on the release page: `Get-FileHash .\echo-aide_v*.exe`.
3. Choose the language, an AI service and what to download. You can skip the AI and change everything later.

Echo looks for new versions by itself and installs one only when you press **Update now**.

With [Scoop](https://scoop.sh), which runs the same `--install` for you:

```powershell
scoop bucket add echo-aide https://github.com/UncleTioma/echo-aide
scoop install echo-aide
```

## First five minutes

1. **Press `Alt+Space`** and type `145 * 12 / 4`, the name of an app, or a question. The same field does all three.
2. **Copy a few things and press `Win+V`.** Pick one with the arrows and press `Enter`: it is pasted where you were.
3. **Turn on the bar** in **Settings > General**: choose **Assistant + Bar**. The Windows taskbar comes back as soon as you switch the bar off or close Echo.
4. **Right-click an empty place on the bar** and choose **Widgets…**. Drag what you like onto it.
5. **Connect an AI** in **Settings > AI** when you need one, and download speech recognition in **Settings > Voice** to talk with `Ctrl+Space`.

The [guide](docs/guide.md) goes through every part in detail.

## Everything it can do

### The bar

Your pinned and running apps with window previews, their recent files on a right-click, the tray with its menus, the clock, the keyboard layout and about 40 widgets. It can stand at any edge of the screen, take the whole edge or a part of it, hide by itself, and hold several screens of widgets that you turn with the wheel.

![The page where widgets are added to the bar](docs/images/gallery.png)

Don't want it? Keep the Windows taskbar and use only the assistant.

### Widgets

Click a widget to open its window. The most used ones are weather, timer with Pomodoro, calendar, music, system load, currency and crypto rates, news and quick settings.

![Windows of the weather, timer, system load, music, quick settings and calendar widgets](docs/images/widgets.png)

Quick settings hold Wi-Fi, Bluetooth, hotspot, airplane mode, sound output, projection, power mode, HDR, volume and the brightness of every display. The [full list of widgets](docs/guide.md#all-widgets) is in the guide.

### Start screen

An empty chat greets you with the day, a sky that follows the weather in your city, and cards: your agenda, the forecast, rates, this PC, news and music. **Customize** chooses which cards there are, their size and order.

### Calendar and notifications

The clock shows the events of Google Calendar or any calendar with an iCal link, and `+` starts a new one. A bell on the bar keeps your Windows notifications; while it is there, Windows' own banners are hidden.

### Search

With the bar on, `Win`, `Win+S` or the search button on the bar opens Spotlight: one field for apps, files, commands, Windows settings, calculations and web addresses.

![Spotlight with an app, a folder and a file found by one word](docs/images/spotlight.png)

### Chat

Ask, continue, come back to it later. Echo reads PDF, DOCX, XLSX and PPTX files, looks at screenshots, shows weather, rates and other answers as cards, and exports what it wrote to DOCX, MD or TXT. Chats have a history, a search and favourites.

![A chat with an answer and a currency converter](docs/images/chat.png)

### Clipboard history and shelf

`Win+V` shows the texts, links, pictures and files you copied, with a preview, search and pinning. The shelf keeps things you want at hand until you take them off. A new screenshot lands on the bar, ready to be dragged into a chat or a folder.

![Clipboard history](docs/images/clipboard.png)

### Recorder

Records your microphone and the sound of the PC on separate channels, so the text shows who said what. Speech becomes text on your PC. Then you can ask about the conversation, or have a summary or a requirements document written.

![A recorded call with its transcript](docs/images/recordings.png)

### Voice

Press `Ctrl+Space` and speak: "set a timer for ten minutes", "weather in Lviv tomorrow", "open Word". Recognition (Parakeet or Whisper) and spoken answers (Piper) run on your PC, without the internet.

### Commands, aliases and workflows

Type `/` to see all commands: `/weather Kyiv`, `/currency 100 USD EUR`, `/remind tomorrow at 10:00 Meeting`, `/ocr`, `/pass 16`, `/speedtest`. An alias is a command of your own: one word that opens a folder, starts a program or runs several steps.

![The list of aliases in the chat](docs/images/aliases.png)

### Themes

Dark, Light and Midnight. Echo can also follow the theme of Windows, and it respects high contrast and switched-off animations.

![Quick settings in the Dark, Light and Midnight themes](docs/images/themes.png)

## Choosing an AI

| If you want | Choose | What you need |
|---|---|---|
| To start quickly | Gemini | A key from Google AI Studio |
| To use the plan you already pay for | ChatGPT | Sign in with your account |
| The models of other services | OpenAI, Claude, DeepSeek or any OpenAI-compatible address | A key from the service |
| Everything on your own PC | Ollama or LM Studio, or the small built-in model | A PC that can run them |
| No AI | Nothing | Everything else works |

You can connect several and switch between them in the text field. Services may charge for what you use, by their own prices. The [guide](docs/guide.md#chat-and-ai) also covers Claude Code.

## Shortcuts

| Keys | Action |
|---|---|
| `Alt+Space` | Chat, or the pill in the "Bar only" mode |
| `Ctrl+Space` | Talk to Echo |
| `Win`, `Win+S` | Search, when Echo replaces the taskbar |
| `Win+V` | Clipboard history and shelf |

You can choose other keys in **Settings > General**.

## Privacy

Echo has no server of its own that collects anything.

| Stays on your PC | Goes to the internet |
|---|---|
| Chats, recordings and their transcripts | What you ask a cloud AI, to the service you chose |
| Clipboard history (encrypted, a day unless pinned) and the shelf | Widgets: weather, exchange rates, news, map search, from public services; your calendar, from its link |
| AI keys and the calendar link, in Windows Credential Manager | Update checks and downloads of models, from GitHub and Hugging Face |

- With a local model your questions stay on the PC.
- Echo can replace names, phone numbers and addresses before it asks a cloud AI. This is a best effort: check what matters.
- What password managers mark as private is not kept in the clipboard history. You can turn the history off in **Settings > General**.
- Please record conversations only if everybody in them knows.

## Questions

**Does it change Windows?** No system files are touched. While the bar is on, the Windows taskbar is hidden; a small second process brings it back if Echo stops for any reason. If it ever does not, run `echo-aide.exe --restore`.

**Does it work without the internet?** Yes: the bar, search, clipboard history, recorder, speech recognition and local models. Weather, rates, news, the calendar and cloud AI need a connection.

**Windows 10?** Not supported.

**How do I remove it?** Windows Settings > Apps > Installed apps > Echo Aide, or **Settings > About** in Echo.

**Something does not work?** Look at the [last part of the guide](docs/guide.md#when-something-does-not-work), then open an [issue](https://github.com/UncleTioma/echo-aide/issues).

## Code signing policy

Releases are not signed yet; this is the policy they will be signed under.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [UncleTioma](https://github.com/UncleTioma). Changes from anyone else are reviewed before they are merged.
- Approvers: [UncleTioma](https://github.com/UncleTioma). Every signing request is approved by hand.
- Only what GitHub Actions builds from this repository is signed.
- Privacy policy: see [Privacy](#privacy). Echo also looks for new versions on GitHub by itself; you can switch that off in **Settings > About**.

## Development

You need Windows 11, Rust 1.90 or newer (MSVC) and, if you like, GNU make.

```bash
cargo run -p echo-app -- --try    # beside an installed Echo; leaves the taskbar alone
make check                        # all tests and clippy
```

| Crate | What is in it |
|---|---|
| `echo-app` | the program `echo-aide.exe`, its windows |
| `echo-core` | logic without Windows, covered by unit tests |
| `echo-platform` | Windows services: taskbar, tray, clipboard, updates |
| `echo-gfx`, `echo-ui`, `echo-motion` | drawing, controls and themes, springs |
| `echo-brain` | AI providers and routing |
| `echo-voice` | recording, speech recognition, speech |
| `echo-docs` | reading and exporting documents |

[How Echo works](docs/architecture.md) · [How to help](CONTRIBUTING.md) · [Report a security problem](SECURITY.md)

Ideas, bug reports and better wording are welcome in [issues](https://github.com/UncleTioma/echo-aide/issues), in English or Ukrainian.

## Licence

[GPL-3.0-only](LICENSE). Libraries, models and voices: [THIRD_PARTY.md](THIRD_PARTY.md).

Echo is not connected with, or endorsed by, the companies whose services it works with. Names in the pictures are made up.
