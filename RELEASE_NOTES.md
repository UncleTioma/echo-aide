# Release notes

[Українською](RELEASE_NOTES.uk.md) · [Full changelog](CHANGELOG.md)

The short version of each **Echo Aide** release. Echo shows it when it offers an update. Versions before 0.51 are in the [changelog](CHANGELOG.md).

## [0.53.0] - 2027-01-02

- **A new start screen.** An empty chat now greets you: the day, the weather, rates, your PC, news and music on cards that you can choose and move.
- **Your calendar under the clock.** Connect Google Calendar or any calendar with an iCal link, and add events with `+`.
- **Notifications in Echo.** A bell on the bar collects them. While it is there, Windows' own banners are hidden; remove the widget to get them back.
- **An easier bar.** Drag widgets onto it, pin apps from search or by dropping a file, and add a Downloads icon.
- **One music player.** Choose it once for the bar and the start screen. Echo Radio is gone.
- **Forecasts for the day and the week,** and a number of fixes to voice answers, the text cursor, the clipboard, the language switch and the battery.
- **Safer.** Updates are now signed and Echo refuses unsigned ones; addresses and connections chosen by the AI wait for your OK.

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

- **Win+V works from the start.** For new users, and for those who come from Echo 0.50, the clipboard history is on. It stays on your PC, encrypted, for a day unless you pin something. Turn it off in **Settings > General**, and it stays off. If yours is off now, Echo offers it once and turns nothing on by itself.
- **Real icons in the search.** Apps, files and folders are shown with their own icons.
- **More Bluetooth headphones connect from Echo.** Those with LE Audio have the Connect button too. If they come back by themselves after Disconnect, Echo tells you.
- **Which display is it?** With several displays, each brightness slider has a number and a name.
- **No more stuck dash.** Currency, crypto and weather widgets come back by themselves after a lost connection.
- **Claude limits, connected by you.** Echo no longer reads the sign-in of Claude Code. If you use the Claude widget, press **Connect** once in **Settings > AI**.
- **Clear about your ChatGPT plan.** The chat shows when it uses the plan and leads to what is left of it.
- **A new English voice, Kristin.** A voice you have already downloaded stays.
- **Gemini quota widget.** It is gone for now; chat with a Gemini key works as before.

## [0.51.0] - 2026-12-29

- **A new Echo.** Rewritten from scratch as a native Windows program. The file is half the size, and it takes several times less memory. Your settings, bar, aliases, chats and AI keys come along on the first start.
- **Clipboard history.** Turn it on in **Settings > General**, then press **Win+V**: texts, links, pictures and files you copied, with search and pinning. It stays on your PC, encrypted.
- **Shelf.** Drop files, pictures or text on the pill and drag them out where you need them. They stay until you take them off; your files stay where they were.
- **Screenshots fly into the pill.** Drag one from there straight into a chat or a folder.
- **Speed test.** Type `/speedtest` or put the widget on the bar: download, upload and ping. One test uses up to 600 MB of traffic.
- **Windows settings in Spotlight.** Type the name of a setting or a system tool to open it.
- **Updates that do not nag.** Echo tells you once about a new version and installs it only when you press **Update now**.
- **Good to know.** To bring over recordings from the old Echo, open the recordings panel, press the gear and choose the import.
