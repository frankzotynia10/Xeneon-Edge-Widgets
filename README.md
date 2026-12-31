# Xeneon Edge widgets

Widgets for the Corsair Xeneon Edge, with or without iCUE, the background helper that powers them, and a set of World of Warcraft raid marker icons for Stream Deck.

| Widget | What it does | Folder |
|---|---|---|
| **Discord voice** | Mute, deafen, Go Live and leave. Shows who's in your voice channel and who's speaking. | `discord-edge/` |
| **Apple Music** | Now playing with album art, playback controls, an audio visualizer and library browsing. Also works in part with [apple-music-rust](https://github.com/cheditx/apple-music-rust). | `apple-music-edge/` |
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
- **Native helper:** `edge-native.exe`, a small Rust program, presses the Discord Go Live keybind and, for Apple Music, reads now playing and runs the visualizer and volume. Its media bridge takes about 3 MB of memory where the PowerShell script it replaced took about 100. The scripts are still there: the helper switches to them by itself if the exe is missing or won't run.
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
