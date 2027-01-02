# Changelog

[Українською](CHANGELOG.uk.md) · [Back to the README](README.md)

What changed for the people who use **Echo Aide**, newest first. For a short version of the latest releases, see the [release notes](RELEASE_NOTES.md).

## The story so far

| Versions | When | What Echo became |
|---|---|---|
| 0.51 | December 2026 | A native Windows program in Rust, with clipboard history, a shelf and a speed test |
| 0.47 – 0.50 | November – December 2026 | Themes, more widgets, a bar at any edge of the screen |
| 0.46 | November 2026 | English and Ukrainian |
| 0.42 – 0.45 | November 2026 | One field for everything, simpler settings, widgets placed by dragging |
| 0.38 – 0.41 | November 2026 | The recorder with transcripts, ChatGPT sign-in, DeepSeek |
| 0.25 – 0.37 | October 2026 | Echo Bar in place of the Windows taskbar |
| 0.10 – 0.24 | September – October 2026 | Calculator, rates, timers, file search, documents, updates |
| 0.1 – 0.9 | September 2026 | Voice, chat, commands and the first AI services |

Versions before 0.51 were a different program inside, written in Go with a browser window. Their code is not in this repository; their history is here so that you can see where things came from.

---

## [Unreleased]

- Echo now checks a signature on updates before offering or installing them.
- AI-selected web addresses now show the full address and wait for Open; only HTTP and HTTPS are accepted.
- Remote Desktop checks host and user names and asks before connecting to an AI-selected destination.
- AI-selected network checks wait for Run in chat and the pill.
- Windows loads the app's imported DLLs from the system directory.
- New Piper and voice downloads are checked against pinned sizes and SHA-256 checksums.
- Claude Code chat starts without configured MCP servers.
- `/browser github.com` now opens bare domains with HTTPS from Spotlight, chat, the pill, and workflows; explicit schemes and local paths are preserved.
- Project Launcher: linked git worktrees (and folders that only hold them) are no longer listed as separate projects.
- Hub: the Rates ticket now lets you pick up to three independent currency or crypto pairs (for example `ETH → USD`, `USD → UAH`, `UAH → PLN`, with optional "None" for the extra pairs), shows each stub row as a full pair with its rate without clipping, groups thousands in large values (no decimals from 10 000 up), fits long numbers, and no longer scrolls the hub behind an open currency dropdown.
- Battery icons and tooltips on the bar and in Quick Settings now show a lightning bolt and plugged-in status whenever the laptop is on AC power, even when Windows does not report it as charging (such as at an 80% charge limit).
- Bar: aligned the crypto ticker's percentage change to the same baseline as the coin and price.
- The keyboard layout indicator on the bar no longer stays on the old language after Alt+Shift, Ctrl+Shift or Win+Space.
- Changing the interface language in the setup wizard or settings now updates the bar, tray menu, dialogs, weather, and chat hub immediately without freezing or clearing cached weather readings.
- Weather: `/weather` and the Weather panel tab now show up to 7 days of forecast below the current weather.
- Hub: the start screen no longer shows the side arrows; Alt+Left / Alt+Right still open the side panels.
- Music player: unified the player choice across the bar music widget, the Hub "Now playing" card, and Settings (carrying over any player or "Don't open anything" saved on the bar in 0.52); changes take effect immediately everywhere, all surfaces offer installed players, "Don't open anything", or another app, and the idle bar widget always shows the plain music note.
- Music widget: clicking the bar widget (every size) or the Hub "Now playing" card opens or launches your chosen player even when another program is playing; when set to "Ask on first click" or "Don't open anything", clicking while playing focuses the playing program's window.
- Settings: added a Player row under General → Hub showing the current Hub "Now playing" player choice and letting you pick an installed player, another app, "Don't open anything", or "Ask on first click".
- Hub: the Now playing card remembers your chosen music player (an installed player or any installed app), shows its name and icon, offers a Change control, and re-opens the chooser if the saved app is missing.
- Hub and bar: added an optional Downloads card (available via Customize) and an optional Downloads bar icon with a popup to open files, reveal them in Explorer, or open the Downloads folder.
- Hub: removed the New Year card (old layouts drop it), kept the greeting summary, added distinct soft card tints and a seamless background in Dark, Light and Midnight, and made Projects a rounded card. Daily Sudoku previews the actual saved game or date-seeded puzzle opened by Play; no streak is shown because solved days are not tracked.
- Fixed widget replies staying blank until the chat was reopened. Loading widgets and empty replies now show their status.

- Hub music cards now offer accessible playback controls and a marked record that spins while playing, respecting visibility and reduced motion.

- Hub cards load saved results and cached readings before opening their panels; This PC has values on its first frame, AI limits explain missing data, and Map follows the weather city unless set separately. Rates can save a base currency and up to three fiat or crypto selections with their sources.

- Balanced the Hub newspaper spacing around measured headlines; short headlines show three further stories.

- Hub tools stay at the bottom with matching side margins; spare window height expands the landscape, while shorter windows keep scrolling.

- Hub card bodies and hourly forecasts now have balanced vertical padding, including short content; page gaps are consistent.

- The default hub now has six small cards: Today, Next 5 days, Rates, This PC, News and Now playing. Removed the repeated currency pair and aligned the clipboard heading with its note strips.

- Drag hub cards to reorder them in normal or Customize mode, with spring previews, edge scrolling and Esc to cancel. Keyboard reorder buttons remain available.

- Fixed live hub landscape paths, wheel direction, connected empty calendars, folder/ticket/clipboard details and compact tools; reset the unreleased layout defaults under a new settings key.

- The empty chat now opens on a calm illustrated sky that follows the season, city daylight and weather. Object-shaped cards scroll together above pinned tools; Customize offers S/M/L sizes and optional five-day weather, clipboard shelf, recorder, map and speed-test cards. Existing saved layouts and actions are preserved.
- Weather widgets now offer Day (next 24 hours) and Week (seven days) forecasts alongside the existing Compact and Detailed current weather. Forecasts use city-local time and your temperature units.

### Added

- **Drag widgets onto the bar.** Drag a preview from the Widgets page straight to the place you want, or onto a screen card. A click still works, and Undo takes a drag back in one step.
- **Your calendar under the clock.** The clock's calendar shows your events from Google Calendar or any calendar with an iCal link, read-only. The link is kept in Windows Credential Manager.
- **Adding events from the clock.** Press `+` in the calendar to fill in an event and open it in Google Calendar, Outlook, or as an `.ics` file to save.
- **Install with Scoop.** This repository is now a Scoop bucket.
- The properties of the program file now show its name and version.
- **Notifications widget on the bar.** Placed by default right after the Echo pill (and added there once for existing bar layouts). Incoming Windows notifications pop out of the pill in a glass card and stay in the bell popup to read, open, or clear; Echo's own notices (such as finished timers) are counted in the bell list too without popping a card. While the widget is on the bar, Windows toast banners are hidden and restored when you remove the widget, exit, after a crash, or via `--restore`.
- **More ways to pin apps to the bar.** Pin or unpin apps (including Store apps) and `.exe` or `.lnk` files from search row actions, drag `.exe` or `.lnk` shortcuts from Explorer or the desktop into any position among your pinned apps with a live sliding preview (or onto an empty part of the bar to append), and see Windows taskbar pin changes without restarting Echo.

### Fixed

- Voice answers sent to the chat window no longer appear in a card above the bar pill as well (errors and widget cards still appear above the pill).
- Clipboard: long links with `|` in their parameters (advertising links) are no longer cut off in the middle.
- The text cursor no longer drifts from the typed text in search and other fields.
- Fields in the timer, calculator, weather and player popups now show the text cursor when empty, and clicking inside them moves it there.

## [0.52.0] - 2026-12-30

- **The search button opens Spotlight.** Clicking the magnifier on the bar now opens Spotlight, which finds apps, files, commands and settings, not files only.
- **The password generator remembers.** The last four passwords are still there when you open it again, until Echo closes. They are never written to disk. The window no longer grows as you generate.
- **Cards over the pill close when you leave.** Rates, weather and other answers go away as soon as you switch to another program or click elsewhere on the bar. A running stopwatch, command or workflow stays, and so does an answer Echo is still writing.
- **The bar stays on its screen.** A bar with several screens went back to the first one every time it hid, whatever your main screen was. Now it comes back where you left it.

## [0.51.3] - 2026-12-30

- **You see when the sound is off.** At 0% the speaker is crossed out on the bar, in quick settings and on the pill, not only when muted.
- **The volume slider has a sound.** Let it go and you hear the new level, as in Windows. It follows your Windows sound scheme.
- **The pill keeps its size while Echo listens.** It no longer covers the widgets beside it.
- **Echo installs itself every time.** A downloaded Echo opens the setup window when it is not installed, also when settings of an earlier Echo are still there. They stay as you left them.
- **Speech on a clean Windows.** Speech recognition, voices and the local AI need the Microsoft Visual C++ library. Where it is missing, Echo says so, and **Settings > Voice** has a button to get it from Microsoft.

## [0.51.2] - 2026-12-30

- **Echo starts on every PC.** Versions 0.51.0 and 0.51.1 did not start where the Microsoft Visual C++ library was missing ("VCRUNTIME140.dll was not found"). Echo now has it inside.
- **If Echo does not start after an update,** install this library from Microsoft and start Echo again: https://aka.ms/vs/17/release/vc_redist.x64.exe Your settings and chats are still there.
- **Good to know.** Speech recognition on your PC still needs the same library.

## [0.51.1] - 2026-12-30

### Clipboard history

- `Win+V` works from the start for new users and for those who come from Echo 0.50. The setup window has a switch for it, and nothing is kept during the setup itself. If you skipped that line, Echo tells you with the first copy or the first `Win+V`.
- Once turned off, it stays off. If yours has been off since 0.51.0, Echo offers it once on the pill and turns nothing on without a click.

### Search

- Spotlight and the suggestions in the chat show the real icons of apps, files and folders. Nothing is read from network, removable or sleeping drives for this.

### AI

- **Claude limits** come from Claude Code's own status line. Echo no longer reads its sign-in. Connect them once in **Settings > AI**; your own status line keeps working, and **Disconnect** brings it back. The numbers come after an answer of Claude Code in a terminal: its VS Code extension does not pass them on. The weekly limits of single models are no longer shown.
- **ChatGPT plan:** a line under the text field says when the chat uses your plan and leads to the usage page. When the limit is used up, or the plan does not allow a request, the chat says so plainly.
- **Claude Code** answers in the chat only when you pick it yourself, never as a fallback. A note says what that means.
- The Gemini quota widget and `/quota gemini` are gone for now. Chat with a Gemini key works as before.

### Quick settings

- Bluetooth headphones that use LE Audio have the **Connect** button too.
- When headphones come back by themselves right after **Disconnect**, the panel says so. Windows does this with some LE Audio headphones, also from its own Settings.
- With several displays, each brightness slider has the number and the name of its display.

### Voice

- The English voice is now Kristin. Lessac and Ryan are no longer offered, because their licences do not suit a free program. If you have already downloaded one, it stays and keeps speaking.
- The short Ukrainian phrase that helps recognition is a synthesized voice with a free licence.

### Updates

- New versions come from the releases on GitHub. Echo checks the size and the SHA-256 of a file before it installs it.

### Fixed

- Currency, crypto and weather widgets no longer get stuck on a dash after a lost connection. They try again after 30 seconds, then less and less often, and soon after the PC wakes up.
- A settings file that cannot be read for a moment is no longer replaced with the default settings.
- With the ChatGPT sign-in, Echo no longer asks for a model that the plan does not list.
- The play button in the recordings panel has smooth edges.

## [0.51.0] - 2026-12-29

**A new Echo.** Rewritten from scratch as a native Windows program, without a browser inside. The file is about 15 MB instead of 31 MB, and with the bar on it takes about 60 MB of private memory instead of about 480 MB. On the first start it brings over the settings, bar layout, aliases, workflows, chats and AI keys of 0.50.

### Added

- **Clipboard history.** Texts, links, pictures and files, with a large preview, search, filters and pinning. `Win+V` opens it, `Enter` pastes into the window you came from. It is encrypted for your Windows account, and what password managers mark as private is not kept.
- **Shelf.** Drop files, pictures or text on the pill, the shelf widget or the window, and drag them out where you need them. They stay until you take them off. Your own files are never moved or deleted.
- **Copied things on the pill.** Screenshots, files and texts show up there for a few seconds and can be dragged on.
- **Speed test** through Cloudflare: download, upload, ping and the last 10 results. `/speedtest`, a button in the System Load window, or a widget of its own. One test uses up to 600 MB; on a metered connection Echo asks first.
- **Windows settings in Spotlight,** together with Control Panel pages and system tools. `/open <name>` does the same.
- **Setup window.** It installs Echo with shortcuts and an entry in Installed apps, for your account only.
- **Downloads in the background.** The speech model shows progress in **Settings > Voice** and goes on after a lost connection or a restart.
- **Updates that do not nag.** Echo looks about once an hour, tells you once, shows what is new, and installs only when you say so.
- Two more modes, "Bar only" and "Assistant + bar"; search across chats; `Ctrl+Z` while editing the bar.
- A widget with two rings for Claude and ChatGPT limits: 5 hours and a week.
- The music widget turns into one button when nothing plays, or hides.
- Your own commands in `commands.yaml` are picked up without a restart.
- The proxy address from Windows settings is used.

### Changed

- A small second process brings the Windows taskbar back if Echo stops for any reason.
- AI keys moved from the settings file to Windows Credential Manager.
- Data moved to `%LOCALAPPDATA%\EchoAide`. The old folder is only read, never changed.
- Text on the screen is recognized by Windows on your PC, not by the AI.
- The Gemini model list shows only the models that answer.

### Removed

- The map widget on the bar. `/map` stays.

### Good to know

- Echo 0.50 installed in Program Files cannot update itself: install 0.51 by hand.
- The settings file of 0.50 stays in `%APPDATA%\EchoAide` with the AI keys in plain text. Delete it when you no longer need the old version.
- Recordings made in 0.50 are brought over with a button in the recordings panel.
- Rare LaTeX formulas stay as they are written. Proxy scripts (PAC) and SOCKS are not supported. Drag and drop does not work with programs that run as administrator.

---

## [0.50.0] - 2026-12-20

- The bar can stand at any edge of the screen. At the left and right edges the widgets are compact and their windows open inwards.
- Its length can be set from 30 to 100 %, at the start, the middle or the end of the edge.

## [0.49.0] - 2026-12-20

- Separate widgets for CPU, RAM, GPU, network and ping, as a ring, a percentage or bars.
- Choice of the source of exchange rates (NBU, PrivatBank, ExchangeRate API) and of any currency pair; a Crypto widget with rates from CoinGecko.
- Right-click an app for its tasks and recent files, to pin it or to close its window.
- Echo can follow the light or dark theme of Windows.
- Pomodoro goes from work to breaks by itself and counts what you finished.
- News in the language of your choice, clearer weather and recorder widgets.

## [0.48.0] - 2026-12-20

- Apps with a similar name are listed one by one in the search.
- Starting an app or a web search from the bar no longer writes to the chat or opens it.
- The pill is cleared after it has started an app.

## [0.47.0] - 2026-11-27

- Three themes: **Dark**, **Light** and **Midnight**.

## 0.46 - 2026-11-20 to 2026-11-21

- **Two languages.** English and Ukrainian everywhere: windows, commands, voice, setup. The speech recognition language is set separately.
- English voices and voice commands.
- Favourite chats, and your own names for chats.
- You choose how many messages of a chat the AI sees: from 10 to 200.
- Coloured dots mark what is new.
- "Assistant only" mode: the window stays open when you switch to another program.
- Fixed: uninstalling from the settings removes everything it should.

## 0.45 - 2026-11-19

- **One field for everything.** The best match is on top: an app, a command, a site or a result. "Ask Echo" and "Search the web" are always there.
- A command runs only when the whole request is that command. "Tell me about the history of exchange rates" no longer opens exchange rates.
- Simple questions can be answered by the small built-in model, if you allow it.
- Every answer says which service gave it.
- Weather, timers, sums and currencies understand many more ways of asking, also in words: "ten minutes", "half an hour".

## 0.44 - 2026-11-19

- Widgets are added by dragging them out of a large gallery that shows how they really look.
- Free groups: each keeps its place on the bar when others grow or the monitor changes.

## 0.43 - 2026-11-17

- Widgets for AI limits, the Recycle Bin and the Windows theme; `/quota`, `/bin` and `/wintheme`.
- With several screens of widgets, one that does not fit moves to the next screen.

## 0.42 - 2026-11-16

- Settings in five sections instead of seven tabs. Every change is saved at once.
- The model is chosen right in the text field, from those that really answer.
- Shortcuts are set by pressing them. Aliases are made in the chat.

## 0.41 - 2026-11-16

- A new default layout of the bar on two screens.
- Battery as stripes or a percentage. Fixed: icons of some running apps, and the music widget no longer pushes its neighbours.

## 0.40 - 2026-11-15 to 2026-11-16

- Sign in with ChatGPT Plus or Pro, without an API key.
- DeepSeek and any OpenAI-compatible service.
- The list of Gemini models comes from the service, with a check of which ones answer.

## 0.39 - 2026-11-13 to 2026-11-14

- **Recorder.** Your microphone and the sound of the PC on separate tracks, a draft while you speak and a full transcript after.
- Questions about a recording, a summary, a requirements document, export to DOCX and TXT.
- Names and numbers can be hidden before the text goes to a cloud AI, and put back in the answer.
- Quiet tracks are made louder; recording survives a change of Bluetooth mode.

## 0.38 - 2026-11-13

- Suggestions without `/`, by what a name sounds like. Short commands: `/weather`, `/calc 2+2`.

## 0.37 - 2026-10-26

- Start an app by its name in Ukrainian letters, without setting up aliases.
- Two speech recognition models to choose from: Parakeet and Whisper.
- Choose when Echo speaks: always, short answers only, or never.
- Fixed: many short Ukrainian commands that were heard wrongly.

## 0.35 – 0.36 - 2026-10-25 to 2026-10-26

- Widgets for Wi-Fi, Bluetooth, hotspot, airplane mode, battery, volume and aliases.
- Several widgets can share one capsule.

## 0.34 - 2026-10-25

- The tray on the bar with the icons of running programs and their menus.

## 0.32 - 2026-10-24

- Widgets are arranged right on the bar.
- Pinned and running apps in one widget.
- A microphone button on the pill, and the weather city is changed in its widget.

## 0.30 – 0.31 - 2026-10-24

- **Echo Assistant became Echo Aide.**
- Several screens on one bar, turned with the wheel or `PageUp` and `PageDown`.
- Pinned apps can be reordered; shortcuts are added by dropping them on the bar.
- Voice models download in the background, and Echo starts without waiting for them.

## 0.28 – 0.29 - 2026-10-23 to 2026-10-24

- Widget gallery with search and previews, several looks for a widget.
- The bar no longer comes up over full-screen games.

## 0.26 – 0.27 - 2026-10-23

- Music widget with the cover and controls of any player.
- The bar shows when Echo is thinking.

## 0.25 - 2026-10-22 to 2026-10-23

- **Echo Bar.** Start, apps, weather, keyboard layout, clock and the Echo pill in place of the Windows taskbar, which always comes back when Echo closes.
- Timer with Pomodoro, calendar, system load, currency and news on the bar.
- Calculator, passwords, IP calculator, file search, projects and terminal without opening the main window.

## 0.24 - 2026-10-21 to 2026-10-22

- Steps of an alias show their output and can be stopped.

## 0.20 – 0.23 - 2026-10-01 to 2026-10-02

- Take a screenshot and ask about it; paste pictures and files with `Ctrl+V`.
- Side panels with widgets, opened with `Alt` and the arrows.

## 0.18 – 0.19 - 2026-09-25 to 2026-09-26

- Password generator, subnet calculator, map, Sudoku and news.
- The window can be resized and remembers its size.
- File search of its own, without extra programs.

## 0.16 – 0.17 - 2026-09-25

- Echo reads PDF, DOCX, XLSX, PPTX and TXT, also scanned ones.
- Files can be dropped on the chat; formulas and links are shown properly.

## 0.13 – 0.15 - 2026-09-24 to 2026-09-25

- Echo installs itself, makes shortcuts, updates itself and removes itself completely.
- Speech starts with the first sentence, without waiting for the rest. Its speed can be set.

## 0.10 – 0.12 - 2026-09-20 to 2026-09-22

- Calculator in the text field, currency and crypto rates, timers, stopwatch and reminders.
- System monitor, file search and a launcher for projects.
- Voice models are optional.

## 0.7 – 0.9 - 2026-09-20

- Commands with suggestions, and starting any installed program.
- OpenAI, Claude, Ollama and LM Studio beside Gemini. If the internet is gone, a local model answers.

## 0.4 – 0.6 - 2026-09-19 to 2026-09-20

- Conversations with memory and a history of chats.
- First-run setup, a choice of Ukrainian voices, and interrupting Echo while it speaks.

## 0.1 – 0.3 - 2026-09-16 to 2026-09-18

- The beginning: a text field on `Alt+Space`, voice on `Ctrl+Space`, answers from Gemini, speech recognition and speech on the PC, the first widgets.
