# How Echo works

The ideas behind the code, and the Windows behaviour that was learned the hard way. Read the parts that touch what you want to change.

## 1. Goals
- Idle private memory ≤ 40 MB on one screen; ≤ 70 MB with chat open; bar visible ≤ 200 ms after start; idle CPU ≤ 0.5 % of one core.
- Nothing runs when nothing happens. No frame loop, no polling of things that can notify us. What must be polled (CPU load, network) is polled only while it is on screen.

## 2. Drawing: Windows.UI.Composition (Visual Layer)
- Create a `DispatcherQueueController` on the UI thread with `CreateDispatcherQueueController` (`DQTYPE_THREAD_CURRENT`, `DQTAT_COM_STA`). Keep the controller alive as long as the thread lives; dropping it breaks the compositor.
- Create `Compositor`. Windows get `WS_EX_NOREDIRECTIONBITMAP` so they have no GDI surface. Get `ICompositorDesktopInterop`, call `CreateDesktopWindowTarget(hwnd, topmost)`, set its `Root` to a `ContainerVisual`.
- Content we draw lives in `CompositionDrawingSurface`s created from a `CompositionGraphicsDevice` (via `ICompositorInterop::CreateGraphicsDevice` on a D2D device). Paint with `ICompositionDrawingSurfaceInterop::BeginDraw/EndDraw` into a `ID2D1DeviceContext`.
- D3D11 device: `D3D_DRIVER_TYPE_WARP` first, then `HARDWARE` (`ECHO_GFX_HW=1` turns the order round). WARP is Windows' software rasterizer. Our pictures are small and change rarely; a hardware driver alone can add ~80 MB to the process. Blur, motion and blending are still done by DWM on the GPU.
- Device loss can happen at any time (`RenderingDeviceReplaced`, `DXGI_ERROR_DEVICE_REMOVED`). Everything on the device must be rebuildable from state.
- Animations (`ScalarKeyFrameAnimation`, `Vector3KeyFrameAnimation`, `SpringScalarNaturalMotionAnimation`, `ExpressionAnimation`) run in DWM on its own thread at each monitor's refresh rate. The app only states targets.
- Do not touch the compositor in a tick that changes nothing: every touch makes it draw a frame.
- The message loop waits in `GetMessageW` with a timer, not in `MsgWaitForMultipleObjects`: the compositor delivers its changes from inside `GetMessageW`. `GetMessageW` handles *sent* messages without returning, so when a window procedure records an event, also post a wake-up message.

## 3. Glass and shapes
- A "surface" (card, island, panel) = backdrop + tint + rim + shadow + content, all bound by `ExpressionAnimation`s to **one `CompositionPropertySet` with five scalars: x, y, width, height, radius**. Springs animate those five; parts can never drift apart while the shape changes.
- Rounded clip: `CompositionGeometricClip` with `CompositionRoundedRectangleGeometry`, size and radius from expressions.
- Shadow: a nine-grid brush (`CompositionNineGridBrush`) over a small pre-painted shadow bitmap; cheaper than `DropShadow` on large shapes.
- Backdrops:
  - **Live**: `Compositor.CreateHostBackdropBrush()` — blurred content of windows behind the window. No screen capture, stays visible in screenshots. It shows what is behind the *window*, not other visuals of the same window; for menus over panels add a second blur (`CreateBackdropBrush` + blur effect).
  - **Wallpaper**: the wallpaper blurred once into a surface (cheap).
  - **Solid**: also used when Windows transparency is off (`UISettings.AdvancedEffectsEnabled == false`) or high contrast is on.
- Effects (`GaussianBlurEffect`, color matrix, composite) need an object implementing `IGraphicsEffect`, `IGraphicsEffectSource` and `IGraphicsEffectD2D1Interop` (effect CLSID, named properties, sources). windows-rs has no ready classes: implement them with `#[implement]`.
- To put a value *at once*, start a 1 ms animation to it. Stopping an animation and setting the value works most of the time and fails now and then: the compositor skips a value it believes is already there. Never start a spring from a value to the same value.

## 4. Motion
- Springs are described by angular frequency ω and damping ratio ζ. Keep an exact analytic model of each running spring (position and velocity at time t). When a motion is interrupted, take position and velocity from the model and start the next spring from there. Do not ask the compositor (its answer is a frame old).
- The `Period` of Windows' spring animation behaves as `1/ω`, not as the oscillation period.
- Layers that move independently: a carrier (enters/leaves the screen edge), the item itself (glide and hover scale by expression), an inner visual for press squash and launch hop.
- Respect `UISettings.AnimationsEnabled` / `SPI_GETCLIENTAREAANIMATION`: values jump, only short fades remain. Echo offers a calm mode and three speeds.

## 5. Views: immediate mode with a record
- A view is `fn(&mut Ui)`. It paints and in the same pass records what it consists of: hit rects with their action, accessible name and role, focus order, and things that must move (progress, caret, wave, running text).
- The record drives hit testing, keyboard focus, hover frames and UI Automation. There is no widget tree that can disagree with the picture.
- Everything that changes has a **topic** (one bit). A message sets bits; a surface repaints only if it cares about one of them. Long lists are painted in strips near what is visible.
- Every view can be rendered to PNG without a window: `echo-aide --render <view> out.png [light] [uk] [scale=1.5]`, with made-up data. The golden pictures in `crates/echo-gfx/tests/golden` are compared with a tolerance.

## 6. One screen
- Each monitor has a pair of windows covering it: a **showing** window (no redirection bitmap, visual tree, `WS_EX_TRANSPARENT`, lets clicks through) and an invisible **input** window whose region (`SetWindowRgn`) is cut to the islands and panels, so clicks elsewhere reach whatever is below.
- One pair per screen lets a pill grow into a panel without resizing any window.
- Neither window appears in Alt+Tab, Win+Tab or "show desktop" (`WS_EX_TOOLWINDOW`, `WS_EX_NOACTIVATE` where right).
- The bar reserves its strip as an app bar (`SHAppBarMessage`), so maximized windows end at it. An auto-hiding bar reserves nothing and keeps a 2 px thread at the edge in the input window.

## 7. Threads and loop
```
wait in GetMessageW → window procedures write events to a queue → events and worker messages
change state and set topics → repaint what cares → publish UIA names → wait
```
- A window procedure only records what happened. Nothing re-enters halfway through a change, so one mutable `App` needs no locks.
- Slow work (files, network, icons, audio, STT, LLM stream) runs on worker threads and answers by message. No tokio; blocking HTTP on threads is cheaper in memory.

## 8. Keyboard hook
- `WH_KEYBOARD_LL` on a thread of its own, running only a small state machine (tested key by key in `echo-core`). If the hook does not return in time Windows removes it silently.
- Compare the machine's idea of held keys with `GetAsyncKeyState`: key-ups vanish behind the lock screen and UAC prompts.
- A release always goes where its press went; otherwise Windows thinks Ctrl is still down.
- Win tap: swallow Win and inject a masking key (0xE8) so Start does not open.

## 9. Taskbar safety
1. Before hiding, write the taskbar's current state to a file; while the file exists there is something to restore.
2. A guard process waits for the main one and restores the taskbar whatever the reason of exit. It is started through an intermediate process that exits at once, so it is not in the main process tree ("End process tree" does not reach it). If Explorer is down, keep retrying for 10 minutes. After a crash it restarts Echo unless Echo ran < 1 minute.
3. If both die, the next start or `echo-aide --restore` finds the file.
4. On `TaskbarCreated` (Explorer restart) hide the new taskbar again.
- Every request to Explorer goes through a dedicated thread with a timeout; the UI never waits on Explorer.

## 10. Icons and handing over focus
- Take icons straight from files (`PrivateExtractIconsW`, `.ico`, `.lnk` targets, AppX logos from the package manifest with scale/theme qualifiers). `IShellItemImageFactory` keeps a 256×256 cache for the whole process life (~48 MB for ~230 apps).
- Search rows (`icons/shell.rs`, `shell/row_icons.rs`): the worker sends the rows first and the icons after them, and stops at the next query. A file asks by its extension (`AssocQueryStringW`), so a type is loaded once. A path on a network, removable or sleeping drive, or a file that is only in a cloud, is never opened for an icon.
- Launching from Spotlight: Windows lets the launched process take the foreground but revokes it at the next key (the Enter release). So the launcher records what it expects, and the first window that is new, or that flashes because it may not come forward, is brought to front by us. If the keyboard has moved on meanwhile, do nothing; if no window comes, give the keyboard back.

## 11. Text input
- Single line: own `TextBox` model in `echo-core` (positions in chars, selection, word moves, undo) + IME via `ImmGetCompositionStringW` and candidate window positioning.
- Multi-line (chat): our own `Editor` in `echo-core`, drawn by `echo-ui`, with the same IME path.

## 12. Files and updates
- Data in `%LOCALAPPDATA%\EchoAide` (override with `ECHO_HOME`, which lets two copies run). Every file is written next to the old one and swapped in (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`). A wrong value falls back alone; an unreadable file is kept as `*.broken`.
- Update: the file is downloaded, checked against the size and SHA-256 of the manifest and must answer `--version`. The running exe is renamed to `echo-aide.old.exe` and the new one takes its place. A `--handover` process waits for the old copy to end, starts the new one and watches it; if it dies or shows no window, the old one comes back.

## 13. Limits of AI subscriptions
- Echo reads no other program's sign-in and asks no server about limits. Everything comes from files on this PC and is cached for a minute.
- **Claude**: Claude Code runs the user's `statusLine` command and hands it a JSON with `rate_limits`. After the user presses Connect, that command is `echo-aide --echo-claude-limits`: it keeps the two limits and the time in `claude-limits.json`, then runs the user's earlier command with the same input and passes its output and exit code on. It works before logging and the instance check, prints nothing of its own and always ends.
- The `settings.json` of Claude Code is edited as text, so every other key, their order and the formatting stay. What was there is remembered in `claude-status-line.json`. A line the user has changed since is left alone.
- On Windows the command goes through Git Bash, or through PowerShell without it. Its text avoids quotes where it can (`~/AppData/...`), because the two shells quote differently.
- **ChatGPT**: the `rate_limits` events in the session logs of Codex.

## 14. Checking things
- `echo-aide --try`: next to the normal taskbar, taskbar untouched. Takes only the text and voice hotkeys (unless another program has registered them) and the volume keys while the pill shows them; no Win tap, no Win+S.
- `ECHO_HOME`, `ECHO_SCREEN=1` (only that monitor), `ECHO_TEST=1` (take neither focus nor clipboard, open no programs, read no stored keys), `ECHO_TASKBAR_DRYRUN=1` (log instead of touching the taskbar).
- `scripts/measure.ps1` sums `PrivatePageCount` and `WorkingSetSize` of Echo processes; sidecars separately.
