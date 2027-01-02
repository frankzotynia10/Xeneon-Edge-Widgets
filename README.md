# Xeneon Edge widgets

Widgets for the Corsair Xeneon Edge, with or without iCUE, the background helper that powers them, and a set of World of Warcraft raid marker icons for Stream Deck.

![The Edge Dashboard filling the 2560×720 screen: Apple Music and Sensor Box on the left, Discord voice in the middle, the Deck on the right](docs/screenshots/dashboard.png)

*The Edge Dashboard at the Edge's full 2560×720, with the "Main" page of its example layout. Sample data, like every picture here.*

| Widget | What it does | Folder |
|---|---|---|
| **Discord voice** | Mute, deafen, Go Live and leave. Shows who's in your voice channel and who's speaking. | `discord-edge/` |
| **Apple Music** | Now playing with album art, playback controls, an audio visualizer and library browsing. Also works in part with [apple-music-rust](https://github.com/cheditx/apple-music-rust): the star and playing playlists need its version 0.3.1 and a setting turned on, and there is no song list or search. | `apple-music-edge/` |
| **Notifications** | Your recent Windows notifications (Outlook, Teams, Discord and more). | `notifications-edge/` |
| **Sensor Box** | GPU and CPU temperature and load, VRAM, system memory, and FPS while you're in a game. | `sensor-box-edge/` |
| **Teams** | Meeting controls (mute, camera, hand, leave), with an optional calendar on the L and XL sizes. | `teams-edge/` |
| **App Launcher** | One-tap buttons for your apps with their real icons. A dot shows which ones are open. | `launcher-edge/` |
| **Weather** | Current conditions, the next hours and the week ahead, from Open-Meteo (no account). | `weather-edge/` |
| **Claude** | Your Claude Code sessions: working, needs you, or your turn. With its plugin also usage limits, context, steps and running agents. Needs a Claude Code hook. | `claude-edge/` |
| **Homelab** | Your Unraid servers: online, ping, CPU, memory, array and Docker containers, plus internet ping. Read over SSH or the Unraid API. | `homelab-edge/` |
| **Timer** | A countdown with presets, pause and ±1 minute. Flashes and beeps when it's done. | `timer-edge/` |
| **Garmin** | Today from your Garmin (Body Battery, sleep, HRV, readiness and more) with 7-day trends, from a self-hosted fitness-sync database. Edge dashboard only. | `garmin-edge/` |
| **Deck** | A button deck in place of the Virtual Stream Deck: hotkeys, text, commands, pages and folders, and a profile that follows the app in front (WoW). Edge dashboard only. | `deck-edge/` |

Each folder has its own README with details and settings.

## What they look like
Each picture is the widget's real page at the size it normally has on the Edge, showing made-up sample data. Click one for that widget's README. They are made by [`docs/screenshots/make.js`](docs/screenshots/README.md).

<table>
<tr>
<td width="50%" align="center" valign="top"><a href="discord-edge/README.md"><img src="docs/screenshots/discord.png" alt="Discord voice widget: five people in a voice channel, one speaking and one muted, three favorite channels, and Mute, Deafen, Go Live and Leave buttons"></a><br><b>Discord voice</b> (M, 840×704)</td>
<td width="50%" align="center" valign="top"><a href="deck-edge/README.md"><img src="docs/screenshots/deck.png" alt="Deck widget: a grid of buttons for a terminal, a folder, OBS, lights and scenes, a mouse battery gauge, and brightness and volume sliders"></a><br><b>Deck</b> (M, 840×704)</td>
</tr>
<tr>
<td width="50%" align="center" valign="top"><a href="teams-edge/README.md"><img src="docs/screenshots/teams.png" alt="Teams widget in a meeting: the status on top, then Mute, Camera, Raise hand and Leave, a row of reactions, and Blur, Share and Chat"></a><br><b>Teams</b> (M, 840×704)</td>
<td width="50%" align="center" valign="top"><a href="claude-edge/README.md"><img src="docs/screenshots/claude.png" alt="Claude widget: usage limits in the header and five Claude Code sessions marked Needs you, Working, Your turn or Idle, with steps, context bars and running agents"></a><br><b>Claude</b> (M, 840×704)</td>
</tr>
<tr>
<td width="50%" align="center" valign="top"><a href="apple-music-edge/README.md"><img src="docs/screenshots/apple-music.png" alt="Apple Music widget: album art, song title, artist and album, a seek bar, a favorite star, play/pause and visualizer bars"></a><br><b>Apple Music</b> (S, 840×344)</td>
<td width="50%" align="center" valign="top"><a href="sensor-box-edge/README.md"><img src="docs/screenshots/sensor-box.png" alt="Sensor Box widget: GPU temperature, usage and VRAM with an FPS badge, and CPU temperature, usage and memory"></a><br><b>Sensor Box</b> (S, 840×344)</td>
</tr>
<tr>
<td width="50%" align="center" valign="top"><a href="homelab-edge/README.md"><img src="docs/screenshots/homelab.png" alt="Homelab widget: two servers with ping, uptime, CPU, memory, array or parity check and Docker containers, plus internet and router ping"></a><br><b>Homelab</b> (S, 840×344)</td>
<td width="50%" align="center" valign="top"><a href="garmin-edge/README.md"><img src="docs/screenshots/garmin.png" alt="Garmin widget: Body Battery, sleep, HRV, readiness, resting heart rate, steps, stress and training load, each with a trend line"></a><br><b>Garmin</b> (S, 840×344)</td>
</tr>
<tr>
<td width="50%" align="center" valign="top"><a href="weather-edge/README.md"><img src="docs/screenshots/weather.png" alt="Weather widget: the current temperature and conditions, and a five-day forecast with highs, lows and rain chance"></a><br><b>Weather</b> (S, 840×344)</td>
<td width="50%" align="center" valign="top"><a href="timer-edge/README.md"><img src="docs/screenshots/timer.png" alt="Timer widget: a countdown ring showing 11:32, preset buttons from 1 minute to 1 hour, minus and plus one minute, and Reset"></a><br><b>Timer</b> (S, 840×344)</td>
</tr>
<tr>
<td width="50%" align="center" valign="top"><a href="launcher-edge/README.md"><img src="docs/screenshots/launcher.png" alt="App Launcher widget: eight app tiles with icons and names, with a bar under the ones that are open"></a><br><b>App Launcher</b> (S, 840×344)</td>
<td width="50%"></td>
</tr>
<tr>
<td colspan="2" align="center" valign="top"><a href="notifications-edge/README.md"><img src="docs/screenshots/notifications.png" alt="Notifications widget at its wide size: the count with Clear and Apps on the left, and recent notifications from Teams, Outlook and Discord as cards with sender, subject and preview"></a><br><b>Notifications</b> (Wide, 1690×344)</td>
</tr>
</table>

There are two ways to run them:
- **Edge Dashboard** (recommended): a Windows app that shows all the widgets full-screen on the Edge, without iCUE. It has an installer and updates itself.
- **iCUE:** import the widgets into iCUE and run the helper from this repo.

## Install the Edge Dashboard
You need Windows 10 or 11 and a Corsair Xeneon Edge. Node.js, git and admin rights aren't needed.

1. Close iCUE, or turn off its Edge dashboard. The two would fight over the screen.
2. Download `Edge-Dashboard-Setup-*.exe` from the [latest release](https://github.com/frankzotynia10/Xeneon-Edge-Widgets/releases/latest) and run it. It isn't signed, so Windows may warn: choose **More info**, then **Run anyway**.
3. Set up the widgets that need it. Files you edit are in `%LOCALAPPDATA%\EdgeDashboard`, in the same folders as in this repo:
   - **Discord:** your own Discord app's client ID and secret ([discord-edge/README.md](discord-edge/README.md))
   - **Homelab:** your servers ([homelab-edge/README.md](homelab-edge/README.md))
   - **Claude:** a Claude Code hook and plugin ([claude-edge/README.md](claude-edge/README.md))
   - **App Launcher:** build it once from your Start menu ([launcher-edge/README.md](launcher-edge/README.md))
   - **Garmin:** your fitness server's address, in the widget's settings ([garmin-edge/README.md](garmin-edge/README.md))

The background helper is included and starts at login. For updates, right-click the tray icon and choose **Check for updates**. Layout, settings and everything else: [edge-dashboard/README.md](edge-dashboard/README.md).

## Use them in iCUE instead
You need **iCUE 5.44 or newer** and **[Node.js](https://nodejs.org) 18 or newer** for the helper (22.13 or newer for Notifications). Sensor Box works without the helper, except for system memory. Deck and Garmin only run on the Edge Dashboard.

1. **Install the helper's dependencies.** In each of these folders, run `npm install`:
   - `discord-edge/helper`
   - `apple-music-edge/helper`
   - `notifications-edge/helper`
   - `teams-edge/helper`
2. **Discord only:** copy `discord-edge/helper/config.example.json` to `config.json`. Then add the client ID and secret of your own Discord app (steps in [discord-edge/README.md](discord-edge/README.md)).
3. **Start the helper at login.** This registers a scheduled task that runs as you, with no admin needed:
   ```powershell
   powershell -ExecutionPolicy Bypass -File edge-helper\install-watchdog.ps1
   ```
4. **Import the widgets.** In iCUE, import the `.icuewidget` files, either from the [latest release](https://github.com/frankzotynia10/Xeneon-Edge-Widgets/releases/latest) or from each widget folder.
   - **App Launcher:** first run `node build.js` in `launcher-edge/`. It fills the app dropdowns from your Start menu and creates `app-launcher.icuewidget`.
   - **Claude:** also add the Claude Code hook (`node claude-edge\install-hooks.js`, see [claude-edge/README.md](claude-edge/README.md)).

## How it fits together
A widget can't start programs or read other apps on its own. So one Node process, the **Edge helper** (`edge-helper/`), runs in the background, and the widgets talk to it over `localhost` WebSockets:

| Widget | Helper port |
|---|---|
| Discord | 6789 |
| Apple Music | 6790 |
| Notifications | 6791 |
| System (Sensor Box memory, sleep cover) | 6792 |
| Teams | 6793 |
| App Launcher | 6794 |
| Claude | 6795 |
| Homelab | 6796 |

- **Watchdog:** a scheduled task starts the helper at login and restarts it if it stops.
- **Native helper:** `edge-native.exe`, a small Rust program, presses the Discord Go Live keybind, reads now playing and runs the visualizer and volume for Apple Music, is the Edge dashboard's key sender for the Deck (keys, volumes, the app in front, mouse batteries), keeps the mouse off the Edge, lists, watches and opens the apps of the App Launcher, draws the Edge sleep cover, and reads and presses the buttons of the Teams meeting window. Its media bridge takes about 3 MB of memory where the PowerShell script it replaced took about 100, the key sender about 2 MB where its script took 60 and more, the mouse lock about 1 MB where its script took 55 to 65, the App Launcher's bridge about 4 MB (8 to 25 once it has saved icons) where its script took 60 to 90, the sleep cover about 2 MB (about 10 while it's on) where its script took 65 to 80, and the Teams bridge about 3 MB where its script took 75 to 140. The scripts are still there: the helper and the dashboard switch to them by themselves if the exe is missing or won't run.
- **Sleep cover:** the helper also provides an Edge "sleep cover", a dimmed wallpaper you toggle from a hotkey or Stream Deck. See [edge-helper/README.md](edge-helper/README.md).

Folder layout: `widget/` is the iCUE widget source (HTML, manifest, translations) and `helper/` is that widget's part of the helper. Rebuild a package with `icuewidget package widget` in the widget's folder. For the App Launcher, edit `widget-src/` and run `node build.js`. `edge-native/` is the native helper's source; the installer ships it built, and in a checkout it's optional (`cargo build --release` in that folder).

## Stream Deck: WoW raid markers
`wow-streamdeck/` has 46 original key icons:
- the 8 target markers and the 8 world markers
- clear buttons
- 25 emotes (Hello, Wait, Pat, Thank You, Cheer, Dance, LOL, Heal me, OOM and more)
- ready check
- a 10-second countdown

The icons come as PNGs and as a Stream Deck icon pack. `SETUP.txt` is a keybind plan for WoW with the Xeneon Edge and Stream Deck. See [wow-streamdeck/README.md](wow-streamdeck/README.md).

## Privacy
There is no account or cloud service behind this, and nothing is collected.
- **Network:** the helpers only listen on `localhost`. These features go online:
  - Discord sign-in and avatars
  - Apple Music album art lookups (can be turned off)
  - the optional Microsoft calendar
  - weather, from Open-Meteo
  - update checks and downloads from GitHub (Edge Dashboard)
- **Your own network:** Homelab and Garmin talk to the servers you set up, and the Deck to your lights. If you connect another machine to the Claude widget, programs on that machine can read its session list.
- **Local only:** secrets, sign-in tokens and per-PC settings are git-ignored and never leave your machine.

This is a personal project, not affiliated with Corsair, Discord, Apple, Microsoft, Elgato or Blizzard.
