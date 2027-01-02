# Echo Aide guide

[Українською](guide.uk.md) · [Back to the README](../README.md)

[First start](#first-start) · [Bar](#the-bar) · [Pill and commands](#the-pill-and-commands) · [Search](#search) · [Chat](#chat-and-ai) · [Voice](#voice) · [Recorder](#recorder) · [Clipboard and shelf](#clipboard-history-and-shelf) · [Aliases](#aliases-and-workflows) · [Updates](#updates) · [Problems](#when-something-does-not-work)

## First start

Run the downloaded file. The setup asks for:

- **Language:** English or Ukrainian.
- **AI service:** you can skip this. Search, widgets, commands and the clipboard history work without it.
- **Files:** where to keep large models, whether to download speech recognition (637 MB or 1.5 GB, depending on the model), whether to keep the clipboard history, and whether to start with Windows.

Echo then installs itself for your Windows account only and needs no administrator rights. You can delete the downloaded file. Speech recognition downloads in the background and goes on after a restart; **Settings > Voice** shows how far it is.

Echo has three modes in **Settings > General**:

| Mode | What you see |
|---|---|
| Assistant only | The usual Windows taskbar; Echo opens with `Alt+Space` |
| Assistant + Bar | Echo Bar instead of the Windows taskbar |
| Bar only | The bar; answers appear above the pill instead of in a chat window |

## The bar

- **Change it:** right-click an empty place and choose **Widgets…**. There you add widgets, drag them where you like, and choose the edge of the screen, the length and the alignment.
- **Reserve space** keeps windows off the bar. **Auto-hide** shows the bar when the pointer touches the edge.
- **Several screens:** when widgets do not fit, use the multiple screens mode and switch with the wheel or `PageUp`/`PageDown`.
- **Apps:** point at an icon to see its windows. Right-click to pin it or open its recent files.
- **Click a widget** to open its details. Right-click it for its own menu.

While the bar is on, the Windows taskbar is hidden. A small second process brings it back if Echo stops for any reason.

### All widgets

Right-click an empty place on the bar and choose **Widgets…**. Most widgets have several looks: an icon, a compact one, a detailed one.

| Group | Widgets |
|---|---|
| Time | Clock with a calendar · Timer with Pomodoro · Notifications |
| Echo & AI | Echo pill · Aliases · Recorder · Claude and ChatGPT quotas |
| Apps & Files | Start · Apps · Search · Projects · Terminal · Recycle Bin · Downloads |
| System | Echo Quick Settings · Quick Settings · Quick toggles · System Tray · Keyboard Layout · System Load · CPU, RAM and GPU usage (GPU: NVIDIA only) · Battery · Windows Theme |
| Network | Network throughput · Ping · Speed test · Wi-Fi · Bluetooth · Hotspot · Airplane mode |
| Audio & Media | Music, for any player · Volume |
| Tools | Calculator · Password · Clipboard · Shelf · IP calculator |
| Weather & News | Weather · Currency · Crypto · News |

### Calendar

Click the clock on the bar and choose **Connect a calendar**. In Google Calendar, open **Settings**, choose your calendar on the left, copy **Secret address in iCal format**, and paste it into Echo. Outlook, Proton and other calendars with an iCal link work too. The link stays in Windows Credential Manager. Press **+** to fill in a new event and open it in Google Calendar, Outlook, or as an `.ics` file to save; until the calendar feed brings it back, Echo shows it as pending. Closing the popup keeps an unfinished event as a draft until you add or cancel it.

Google can take a while (sometimes hours) to pass new or changed events on to its iCal feed.

### Notifications

The bell widget collects Windows notifications: a new one grows out of the pill and stays in the bell's list to read, open or clear. While the widget is on the bar, Windows' own banners are hidden. They come back when you remove the widget or close Echo; `echo-aide.exe --restore` brings them back too.

### Quick settings

The **Echo Quick Settings** widget opens a panel with Wi-Fi and its networks, Bluetooth and its devices, airplane mode, hotspot, dark mode, sound output, projection, power mode and HDR, and with sliders for the volume and the brightness of every display. A tile that your PC does not support is not shown. Cast, night light, energy saver and accessibility open their own pages of Windows.

Audio devices have a **Connect** and a **Disconnect** button. Some LE Audio headphones come back by themselves a few seconds after they are disconnected; Windows cannot hold them off either. Put them in their case or switch them off.

### Themes

**Settings > General** has Dark, Light and Midnight, and a switch to follow Windows.

## The pill and commands

The pill is the field with the star on the bar. Click it and type a question, or press the microphone. Short answers appear right above it; longer ones can be opened in the chat.

Type `/` to see all commands. They are all here:

| Command | What it does |
|---|---|
| **Everyday** | |
| `/weather Kyiv` | Forecast. `/weather set London` changes the default city |
| `/currency 100 USD EUR`, `/crypto 1 BTC USD` | Rates and conversion |
| `/calc (145 * 12) / 4` | Calculator |
| `/timer 15m Tea`, `/remind tomorrow at 10:00 Meeting` | Timer and reminder |
| `/stopwatch` | Stopwatch with laps |
| `/news it` | News by topic: `it`, `ai`, `world`, `science`, `business`, `gaming` |
| `/map Kyiv` | Map with a search |
| `/sudoku` | A game while you wait |
| **Files and programs** | |
| `/find report` | Files on the PC |
| `/open display` | A Windows setting or a system tool |
| `/project`, `/code`, `/cursor` | Your projects, opened in the editor you like |
| `/wt`, `/browser` | Windows Terminal, web browser |
| `/clipboard`, `/shelf`, `/bin` | Clipboard history, shelf, Recycle Bin |
| `/workflow` | Your aliases and workflows |
| **Screen and sound** | |
| `/screen`, `/ocr` | Ask about a screenshot, or read the text in it |
| `/record` | Start or stop the recorder; `/record pause` pauses it |
| **System and network** | |
| `/stats` | Processor, memory and disks |
| `/speedtest` | Download, upload and ping. One test can use up to 600 MB |
| `/ip 192.168.1.1/24` | Subnet calculator |
| `/pass 16` | A strong password |
| `/wintheme` | Light or dark Windows |
| **Echo** | |
| `/model gemini` | Another AI service |
| `/quota` | How much of your Claude and ChatGPT limits is used |
| `/settings` | Settings |

The names of installed programs work as commands too: `/steam`.

## Start screen

A chat with no messages shows a greeting, a sky that follows the season, daylight and weather of your city, and cards. **Customize** adds, removes, resizes and reorders them; you can also drag a card. The music card opens the player you choose, the same one as the bar widget (**Settings > General > Hub**).

## Search

With the bar on, press `Win` or `Win+S`, or click **Search** on the bar. Type the name of an app, a file, a Windows setting (`display`, `bluetooth`), a calculation (`12% of 3400`) or a web address.

`Enter` opens the selected line. `Shift+F10` shows other actions, such as running as administrator or showing the file in its folder.

## Chat and AI

Press `Alt+Space`. The button with the model name switches the service and the model; `/model gemini` does the same.

| Service | What you need |
|---|---|
| Gemini, OpenAI, Claude, DeepSeek | An API key from the service. It may cost money, by the service's own prices |
| ChatGPT | Sign in with your ChatGPT account in **Settings > AI** |
| Claude Code | The Claude Code program, installed and signed in. Echo runs your own Claude Code with your subscription. Anthropic's rules on this are not clear-cut; an API key is the safe way |
| OpenAI-compatible address | The address, and a key if it asks for one |
| Ollama, LM Studio | The program running on your PC |
| Built-in model | A download in **Settings > AI**. Small, private, good for simple questions |

While the chat uses your ChatGPT plan, a line under the text field says so. **Manage usage** opens the OpenAI page with what is left.

Drop files on the chat or use the paper clip. The camera button takes a screenshot. An answer can be copied or exported to DOCX, MD or TXT.

**Hiding personal data.** Echo can replace names, phone numbers, email addresses and the like with marks before a request leaves the PC, and put them back in the answer. You can look at the result first. It does not catch everything.

### Subscription limits on the bar

The Claude and ChatGPT quota widgets show how much of your limits is used. ChatGPT's numbers come from the logs Codex keeps on this PC.

Claude's come from Claude Code. Press **Connect** at **Claude limits** in **Settings > AI**: Echo adds itself to the status line in the `settings.json` of Claude Code and keeps a copy of the file beside it. Your own status line keeps working. The numbers appear after the first answer of Claude Code in a terminal (its VS Code extension does not pass them on) and need a Claude subscription. Echo does not read your sign-in and does not touch your account. **Disconnect**, or uninstalling Echo, brings your own status line back.

## Voice

Press `Ctrl+Space` and speak. You need a speech recognition model from **Settings > Voice**:

- **Parakeet** (637 MB): fast. A good first choice.
- **Whisper** (1.5 GB): more accurate, but needs an NVIDIA graphics card.

To hear answers, download a voice in the same place and choose when Echo should speak.

## Recorder

`/record` or the recorder widget starts it. Your microphone and the sound of the PC are written as two channels, so the text shows who said what: you or the others.

When you stop, Echo turns the recording into text on your PC. From there you can listen, name the speakers, ask questions about the conversation, and make a summary or a requirements document. Summaries use the AI service you chose, so with a cloud service the text goes there; switch on **Anonymize** if it should not carry names.

Before you record a call, tell the people in it. In many countries the law requires it.

## Clipboard history and shelf

`Win+V` opens both in one window. Arrows move, `Enter` pastes, `Ctrl+P` pins, `Shift+Del` deletes. Start typing to search.

- An entry is deleted after a day unless you pin it. **Settings > General** offers 8 hours or 7 days too.
- It is encrypted for your Windows account and never leaves the PC.
- What a program marks as private, as password managers do, is not kept.
- The **shelf** holds things until you take them off. Drop a file, a picture or text on the pill, and drag it out where you need it. Your files stay where they were.
- A new screenshot lands on the pill, and you can drag it straight into a chat or a folder.

Turned off in Echo, `Win+V` opens the clipboard history of Windows again.

## Aliases and workflows

An alias is a word of your own for an app, a folder, a web address or a command. Press the lightning button, then **New alias**. With several steps it becomes a workflow: `/work` can open your editor, a folder and a web page at once.

## Updates

Echo looks for a new version about once an hour and tells you once. Nothing is installed until you press **Update now**; settings and data stay. If a new version does not start, the previous one comes back by itself.

You can check by hand in **Settings > About**.

## Where things are

| What | Where |
|---|---|
| Program | `%LOCALAPPDATA%\Programs\EchoAide` |
| Settings, chats, recordings, log | `%LOCALAPPDATA%\EchoAide` |
| AI keys and calendar link | Windows Credential Manager |

## When something does not work

**Windows does not let me run the file.** The file is not signed with a paid certificate yet. Press **More info**, then **Run anyway**. The [README](../README.md#install) says how to check that the file is the right one.

**The Windows taskbar did not come back.** Press `Win+R` and run:

```
%LOCALAPPDATA%\Programs\EchoAide\echo-aide.exe --restore
```

**`Win+V`, `Alt+Space` or `Ctrl+Space` does something else.** Another program has taken the keys. Close it, or choose other keys in **Settings > General**.

**The microphone does nothing.** Look in **Settings > Voice** whether the model has been downloaded and which microphone is chosen. In Windows Settings > Privacy & security > Microphone, desktop apps must be allowed.

**Weather, rates or AI say "timed out", mostly the first time.** A VPN is often the reason: its DNS server does not answer, and every first request waits for it. Switch the VPN off and try again.

**Behind a company proxy.** Echo uses the proxy from Windows Settings > Network & internet > Proxy. Automatic configuration scripts (PAC) and SOCKS are not supported yet.

**Something else.** Open an [issue](https://github.com/UncleTioma/echo-aide/issues/new/choose). The log is `%LOCALAPPDATA%\EchoAide\echo.log`; read it and remove anything private before you attach it.
