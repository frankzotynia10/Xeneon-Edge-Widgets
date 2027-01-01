# Edge dashboard (iCUE-free)

![The Edge Dashboard filling the 2560×720 screen: Apple Music and Sensor Box on the left, Discord voice in the middle, the Deck on the right](../docs/screenshots/dashboard.png)

Shows the widgets full-screen on the Xeneon Edge **without iCUE**. It's a small Electron window, which uses about 270 MB with five widgets, compared with iCUE's growing memory use. It replaces iCUE completely for the Edge: you can uninstall iCUE.

What it has:
- **Window and layout:** every widget, several pages, and a layout editor in the settings window. It can import your iCUE settings.
- **Sensor Box:** sensors from LibreHardwareMonitor, FPS from PresentMon.
- **Deck widget**, in place of the Virtual Stream Deck:
  - hotkeys, text, commands, starting apps, pages, folders, and app profiles
  - Elgato Key Light, Philips Hue and Hue Sync, OBS and ShadowPlay buttons, with live state
  - volume and brightness sliders
- **Mute lights:** a Hue light turns red while you're muted in Teams or Discord.
- **Mouse lock:** keeps the mouse off the Edge, while touch still works.

To get it, see [Install it](#install-it). The installed app is in the Start menu and starts at login; you can turn that off in the tray menu.

## Pages
Your pages are in `layout.json`. It's yours alone: git ignores it, and the first start makes it from `layout.example.json`. It can have several pages, each with its own layout. Ways to switch:
- **Alt+← / Alt+→** from any app, like iCUE. They wrap around.
  - These are global hotkeys, so they take Alt+← (Back) from browsers too, the same as iCUE does.
  - Change them with `"pageKeys": { "previous": "...", "next": "..." }` in `layout.json`, using Electron key names. Set one to `""` to turn it off.
  - If another app already has the key, `dashboard.log` says so.
- Dots fade in at the bottom for a moment to show which page you're on.
- **From anything else, like a Stream Deck key:** `POST http://127.0.0.1:6800/api/page` with `{"step": 1}`, `{"step": -1}` or `{"index": 0}`, and the header `x-edge-dashboard: 1`.

Every page stays loaded, so switching is instant and the widgets stay connected. The dashboard remembers the page you were on.

The example pages (`layout.example.json`):
1. **Meetings:** Music and Sensor Box (S), Notifications (M), Teams (M).
2. **Main:** Music and Sensor Box (S), Discord (M), Deck (M).
3. **Weather:** full width.

Slots match iCUE's: 840×344 (S), 840×704 (M) or 2540×704 (full), in three columns at x = 10, 860 and 1710, edge to edge.

## Editing the layout
Tray → **Settings…** → **Layout** (at the top of the list).
- **Pages:** tabs for each page. **+ Page** adds one, ◀ ▶ reorder them, and **Delete page** removes one. The first page is where the dashboard starts.
- **The screen:** a 3 × 2 grid of iCUE-sized cells.
  - Click an empty cell to add a widget in a size that fits there: S, Wide (2 cells), M (tall), L (2 × 2), Strip (a full-width row) or Full.
  - Click a widget to change it, resize it or remove it, or drag it to a free spot.
- **Save and show on the Edge** writes `layout.json` and reloads the dashboard. **Undo changes** throws away anything not saved.
- A widget can be on as many pages as you like.
- A new widget folder has to be added to `widgets.json` by hand, with its own port, and the dashboard restarted.

## Tray icon and log
The dashboard has a tray icon (a little blue Edge) in the notification area. Its menu has:
- **Status:** whether it's on the Edge or waiting for it, and whether the mouse lock is on.
- **Show on Edge:** re-pins the window.
- **Settings…**
- **Reload widgets**
- **Mouse lock** (on/off)
- **Start at login:** a Task Scheduler task ("Edge Dashboard", made by `login-task.ps1`) that starts it as soon as you sign in. The Windows Startup list runs its apps one at a time, so it used to wait about 2 minutes behind OneDrive and Docker Desktop.
- **Open log**
- **Quit**

The mouse lock choice is saved in `prefs.json`, which is git-ignored. Anything else in that file is left as it is.

Everything that happens goes to **`dashboard.log`**: the Edge found or lost, re-pins, the mouse lock starting or stopping, crashed pages and errors. At 1 MB it rolls over to `dashboard.log.old`. Starting a second copy just brings the running one back up.

## Mouse lock
When the dashboard runs on the Edge, a mouse lock keeps the **mouse** off the Edge, like iCUE's. **Touch** still works.
- **How it works:** a low-level mouse hook drops mouse moves that would land on the Edge. Windows tags taps from the touchscreen and pen, and those pass through.
- **After a tap:** the next real mouse move sends the cursor back to where it was on your main screen.
- **Turning it off:** untick **Mouse lock** in the tray menu. Or, to change the default for everyone, set `"mouseLock": false` in `layout.example.json` (yours: `layout.json`).
- **When it runs:** only in Edge mode, not with `--dev`. The dashboard restarts it if it stops.
- **What runs it:** `edge-native.exe`, a small native program (source in `../edge-native`), or the PowerShell script `mouse-lock.ps1` where the exe isn't there or won't run. `dashboard.log` says which: `Started mouse lock (pid ...) via edge-native` or `via powershell`. The exe takes about 1 MB of memory, the script about 55.
  - A `screen` size in `layout.json` that isn't in whole numbers goes to the script.
  - To force the script, put `"native": false` in `prefs.json` (make the file with `{ "native": false }` if it isn't there) and restart the dashboard. That one setting covers both the mouse lock and the Deck's key sender.

## Settings
- **Opening it:** choose **Settings…** in the tray menu. The settings window opens on your main screen. Outside Electron, open `http://127.0.0.1:6800/settings`.
- **What's on it:** the page is built from each widget's own setting definitions, so new settings show up on their own. Changes apply on the Edge right away; iCUE's equivalent is `onDataUpdated`.
- **Import from iCUE:** copies what you set in iCUE. The command-line version is `node import-icue.js`, or `node import-icue.js --dry-run` to see what it would import.
  - It reads `%APPDATA%\Corsair\CUE5\dashlcd\storage`.
  - If a widget is on several iCUE pages, it takes the copy with the most settings.
- **Who can change settings:** only the dashboard's own pages. Changes need an `x-edge-dashboard` header, which other websites can't send to it.

## Sensors (Sensor Box)
The Sensor Box gets its temperatures and loads from **LibreHardwareMonitor** in place of iCUE's sensor plugin.
- **Install:** `winget install LibreHardwareMonitor.LibreHardwareMonitor`. It installs the PawnIO driver, which needs admin.
- **Run it as admin**, then tick **Options → Run On Windows Startup**:
  ```powershell
  Start-Process "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\LibreHardwareMonitor.LibreHardwareMonitor_Microsoft.Winget.Source_8wekyb3d8bbwe\LibreHardwareMonitor.exe" -Verb RunAs
  ```
- **Its web server must be on:** Options → Remote Web Server → Run, on `127.0.0.1:8085`. A different address can be set with the `LHM_URL` environment variable.
- **Automatic sensors:** the widget's defaults are picked on this PC. They are GPU core temperature and load, and GPU memory (preferring the NVIDIA card over the CPU's built-in Radeon), plus CPU total load and Tctl/Tdie. `node sensors.js` prints what it picks.
- **Choosing other sensors:** on the settings page, each sensor setting is a dropdown with "Automatic" plus every sensor, grouped by hardware.
- **Not imported from iCUE:** sensor picks. iCUE saves them as its own IDs, which mean nothing here, so they stay on Automatic.
- **If LibreHardwareMonitor isn't running:** the values show `--`, and the settings page says so.
- **FPS** (the pill next to GPU) comes from **PresentMon**, Intel's open-source frame tool:
  - **Install:** `winget install Intel.PresentMon.Console`.
  - **Permissions:** it needs admin or membership in the **Performance Log Users** group. Join with `Add-LocalGroupMember -Group "Performance Log Users" -Member $env:USERNAME` in an admin PowerShell, then sign out and back in.
  - **When it shows:** only for the app in front, and only while its window fills the screen (borderless or exclusive fullscreen). Browsers and chat apps don't get one.
  - **Running cost:** PresentMon runs only while the Sensor Box is asking, stops 20 s after, and costs about 0.3% CPU and 13 MB while running.
  - Set the `PRESENTMON` environment variable to use a different `presentmon.exe`.
- **Duplicate IDs:** LibreHardwareMonitor sometimes gives two sensors the same ID (GPU Memory and GPU Bus). The second one gets its name added, e.g. `/gpu-nvidia/0/load/3~GPU Bus`.

## Deck
The Deck widget (`deck-edge/`) is a button deck in place of the Virtual Stream Deck. Its buttons are in **`deck.json`** (git-ignored); `deck.example.json` is used until you have one.
- **Profiles:** each one has its own pages and grid. A profile with `"apps": ["Wow"]` shows while that process is in front. The first profile shows otherwise. Alt+Tab, the taskbar and Start don't count as switching apps.
- **Pages and folders:** swipe or use page buttons to change page. A folder opens from a button and has a Back button.
  - With no taps for 15 seconds, a folder goes back to the page it was opened from, like Stream Deck.
  - Each tap restarts the countdown.
  - Set it per folder under **Go back after** (`"returnAfter"` in seconds; 0 stays put).
- **Actions:**
  - hotkey (`keys`), type text (`text`, optional Enter), start or switch to Start menu apps (`app`, `apps: [id...]`), open a command line (`open`)
  - next or previous page, folder, back
  - lights: `keylight`, `hue-scene`, `hue-room`, `huesync` (see Lights below)
  - `shadowplay` (**`shadowplay.js`**): NVIDIA ShadowPlay (the NVIDIA App overlay).
    - Actions: save replay, instant replay on/off, record, screenshot, overlay, mic, photo mode, game filter and the performance overlay.
    - NVIDIA has no API, so it sends the overlay's hotkey. The hotkeys are read from the NVIDIA App's own settings in the registry, so changing them there changes the button.
  - `obs` (**`obs.js`**): OBS Studio over its built-in WebSocket (obs-websocket 5).
    - Actions: record, record pause, stream, replay buffer, save replay, virtual camera, switch scene, mute an input.
    - The buttons light up from OBS's own events: REC, LIVE, the current scene, MUTED. They dim while OBS isn't running.
    - **Setup:** in OBS, open Tools → WebSocket Server Settings and tick **Enable**. Then paste the password into Settings → Deck → **Connections** → OBS Studio. It's kept in `obs.json` (git-ignored) and never sent back to the page.
  - `jiggler` (**`jiggler.js`**): the [mousejiggler-cli](https://github.com/frankzotynia10/mousejiggler-cli) toggle, like its Stream Deck plugin.
    - A press pauses it for the rest of today, or resumes it.
    - The button shows ACTIVE, IDLE, PAUSED, STOPPED or OFF, with the plugin's on/paused images (`icon` / `iconOff`).
    - The jiggler keeps running from its own scheduled task. This only reads its schedule and writes `pause.json`.
  - `edge-sleep`: the Edge helper's sleep cover, called directly. It needs no hotkey, so set `"hotkey": ""` in `edge-helper/sleep.json` to free Ctrl+Alt+Shift+F10 for WoW.
  - `pending`, a dimmed button that does nothing
- **Editing:** tray → **Settings…** → **Deck**.
  - Pick a profile and page, then click a button to change its title, image, action and keys.
  - **Record** captures a key combo.
  - Drag one button onto another to swap them.
  - Changes save right away and the Edge updates.
- **Import from Stream Deck:** on the same page, or `node import-streamdeck.js`. Add `--dry-run` to just print what it would import.
  - It reads the Virtual Stream Deck profiles (the Edge's) from `%APPDATA%\Elgato\StreamDeck\ProfilesV3` and copies their key images to `deck-icons/` (git-ignored).
  - Discord and weather keys are left out.
  - The mouse jiggler key comes over with its plugin's images.
- **Images:** pick from the imported Stream Deck images (`sd/…`) or the WoW icon pack (`wow/…`, from `wow-streamdeck/png`).
- **How keys are sent:** a key sender stays running and sends the keys with `SendInput` to the app in front. It also reports which app that is, for the profiles.
  - It's `edge-native.exe`, a small native program (source in `../edge-native`), or the PowerShell script `deck-keys.ps1` where the exe isn't there or won't run. `dashboard.log` says which: `Started deck key sender (pid ...) via edge-native` or `via powershell`.
  - The installed Edge Dashboard ships the exe. A git checkout without it uses the script automatically; to get the exe there too, run `cargo build --release` in `edge-native/` (needs [Rust](https://rustup.rs)).
  - To force the script, put `"native": false` in `prefs.json` (make the file with `{ "native": false }` if it isn't there) and restart the dashboard. It covers the [mouse lock](#mouse-lock) too: both then run their scripts.
- **Batteries:** the key sender, on a thread of its own (`battery.cs` in the script), asks wireless mice and keyboards for their battery once a minute: Razer and Pulsar receivers with their own USB reports, Logitech with HID++ 2.0, Bluetooth LE from what Windows already reads. Only questions are sent, never settings.
  - The Edge window never takes focus, so keys go to the game.
  - The widget only sends which button was pressed. The server looks up what that button does in `deck.json`, so a web page can't make it send keys.
- **Lights** (`lights.js`, all local, no cloud). Their status is on the Deck settings page under **Lights**, with **Pair** and **Search again**.
  - **Elgato Key Light:** found by mDNS and controlled over its HTTP API on port 9123. Nothing to set up.
  - **Philips Hue:** found by mDNS and controlled over the bridge's v2 API. It needs pairing once: press the link button on the bridge, then click **Pair** (or run `node lights.js pair`).
    - The app key is kept in `lights.json` (git-ignored).
    - The bridge's certificate is checked against its bridge ID.
  - **Hue Sync:** the Hue Sync PC app's local WebSocket (127.0.0.1:24851). It needs Settings → **Third-party control** on in Hue Sync.
  - **Live state:** checked every 4 s and right after a tap. Lit rooms, active scenes, a Key Light that's on and Hue Sync while syncing get a glow bar. Brightness and temperature buttons show the current value.
  - **Imported lights:** the Stream Deck importer maps Elgato's Hue, Control Center and Hue Sync keys straight onto these. `node import-streamdeck.js --upgrade-lights` fills in placeholders from an older import without touching anything else.
  - `node lights.js` prints what it finds.
- **WoW:** one tap sends one key combo. There are no timed sequences, to stay within Blizzard's rules.

## Mute lights
A Hue colour light turns red while you're muted, and goes back to how it was when you unmute or leave.
- **Teams:** while you're muted in a meeting.
- **Discord:** while you're muted or deafened in a voice channel.
- **Setup:** Settings → **Deck** → **Mute lights**. Pick a light for each, switch it on, and use **Test** to see it go red for 3 seconds. Teams and Discord can use different lights or the same one.
- **Where the mute state comes from:** the Edge helper's Teams and Discord feeds (ports 6793 and 6789). If the helper stops, the light goes back to normal.
- **If the dashboard crashes while a light is red:** its old state is kept in `mute-lights.saved.json` and put back on the next start.
- Local files (git-ignored): `mute-lights.json` (your choices) and `mute-lights.saved.json`.

## Install it
Download `Edge-Dashboard-Setup-*.exe` from the [latest release](https://github.com/frankzotynia10/Xeneon-Edge-Widgets/releases/latest) and run it. No admin, git or Node.js needed. It isn't signed, so Windows may warn the first time: choose **More info**, then **Run anyway**.

- **Updates:** it looks for a new version every 4 hours. Tray → **⬆ Update available**, or the same button in Settings, installs it and starts the dashboard and the helper again. Nothing installs without that click.
- **Coming from a git checkout:** the first start stops the old copy, brings along your layout, settings and logins, and points the scheduled tasks and the Claude hook at the installed files. The checkout itself isn't changed; once all is well you can delete it.
- **Start it by hand:** open **Edge Dashboard** from the Start menu. Starting it when it's already running does nothing.
- **Your files** are in `%LOCALAPPDATA%\EdgeDashboard`, in the same folders as in the repo (e.g. `discord-edge\helper\config.json`). Updates and uninstalling leave them there.
- **Something wrong after an install?** See `setup.log` in that folder. A setup that fails puts back what was running before and tries again on the next start.

**New release:** merging a change doesn't update anyone's app; that takes a release. Push a tag like `v1.4.0`. GitHub builds the installer, tests it on Windows (install over a checkout, update, uninstall) and publishes the release. Setting the same version in `installer/package.json` keeps test builds in step.

## Run it from the repo
For working on the code. It needs [Node.js](https://nodejs.org) 18 or newer and the Edge helper running (steps 1 to 3 under "Use them in iCUE instead" in the [main README](../README.md)). Quit the installed app first, because both use port 6800. In `edge-dashboard/`:
```powershell
npm install
npx electron . --dev
```
- `--dev` opens a framed 1280×360 preview window on your main screen.
- `npx electron .` pins a borderless window to the Edge. It finds the Edge as the 2560×720 display, and the window stays on top without taking focus, so tapping it never pulls focus out of a game. It has no taskbar button, and it puts itself back in front of the taskbar twice a second, because Windows won't move the taskbar away for a window like this. While the Edge sleep cover is on, it stays behind the cover instead (`stay-in-front.js` asks the Edge helper).
- `node server.js` serves only the page, so you can open `http://127.0.0.1:6800/` in a browser.

Close iCUE (or turn its Edge dashboard off) first, or the two will fight over the screen.

**Start menu shortcut** (per user, no admin), so you can start it from Start as "Edge Dashboard":
```powershell
$d = (Resolve-Path .).Path; $s = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path ([Environment]::GetFolderPath('Programs')) 'Edge Dashboard.lnk'))
$s.TargetPath = "$d\node_modules\electron\dist\electron.exe"; $s.Arguments = "`"$d`""; $s.WorkingDirectory = $d; $s.IconLocation = "$d\resources\app.ico,0"; $s.Save()
```
Run it in `edge-dashboard/`. Starting it when it's already running does nothing.

## How it works
- **`widgets.json`** (in git) maps each widget to its folder and its own port (6801–6812). **`layout.json`** (yours, git-ignored) has `pages`, which places widgets on the 2560×720 screen, plus the screen size, page keys and mouse lock. The server puts the two together. Each widget gets its own origin and storage, like separate widgets in iCUE. A widget can be on several pages.
- **`server.js`** serves the dashboard on port 6800 and each widget on its own port. It injects the saved settings and `shim.js` into each widget's `index.html`.
  - It also serves the settings API: `/api/widgets`, `/api/settings`, and live events at `/api/events`.
  - `/api/sensors` returns the LibreHardwareMonitor sensors (read by **`sensors.js`**) and the automatic picks.
- **`settings.html`** is the settings page, and **`import-icue.js`** is the iCUE importer. It decodes iCUE's saved values from Qt's binary format: switches, numbers, text and colors.
- **`shim.js`** stands in for the parts of iCUE the widgets use:
  - Each `<meta name="x-icue-property">` becomes a global, set from `settings.json` or from the tag's `data-default`.
  - It calls `icueEvents.onICUEInitialized()` after load and sets `iCUE_initialized`.
  - It sends setting changes to `icueEvents.onDataUpdated({settings})`.
  - `plugins.Sensorsdataprovider` polls `/api/sensors` every second and sends `sensorValueChanged` for the sensors a widget watches.
  - `plugins.Fpsdataprovider` polls `/api/fps` (from **`fps.js`**) every second and sends `fpsUpdated` / `fpsAvailabilityChanged`.
- **`settings.json`** (git-ignored) holds per-widget values, keyed by widget id, e.g. `{ "discord": { "accentColor": "#5865F2" } }`.
- **`main.js`** is the Electron window. It re-pins to the Edge when displays change.
- **`installer/`** (next to this folder) builds the installed app: `boot.js` starts it, `sync.js` puts the files in your working folder and `updater.js` handles updates.

The widgets still need the Edge helper running. The installed app takes care of that.
