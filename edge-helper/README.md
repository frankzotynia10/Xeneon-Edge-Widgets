# Edge helper (combined)

One Node process that runs the helpers for all the Xeneon Edge widgets:

| Widget | Code | Port | Log |
|---|---|---|---|
| Discord | `discord-edge/helper` | 6789 | `discord-edge/helper/helper.log` |
| Apple Music | `apple-music-edge/helper` | 6790 | `apple-music-edge/helper/helper.log` |
| Notifications | `notifications-edge/helper` | 6791 | `notifications-edge/helper/helper.log` |
| System (Sensor Box memory, Edge sleep cover) | `edge-helper/system.js` | 6792 | `edge-helper/system.log` |
| Teams | `teams-edge/helper` | 6793 | `teams-edge/helper/helper.log` |
| App Launcher | `launcher-edge/helper` | 6794 | `launcher-edge/helper/helper.log` |
| Claude | `claude-edge/helper` | 6795 | `claude-edge/helper/helper.log` |
| Homelab | `homelab-edge/helper` | 6796 | `homelab-edge/helper/helper.log` |

The installed Edge Dashboard sets all of this up by itself, in `%LOCALAPPDATA%\EdgeDashboard` and with its own copy of Node.js. The commands below are for running it from the repo.

This folder also holds the startup watchdog (`watchdog.js`, `run-watchdog.vbs`, `install-watchdog.ps1`, log in `watchdog.log`) and `sleep-toggle.vbs`.

Each widget keeps its own folder, config and log, so the widgets didn't change. Apple Music's bridges are still separate child processes: the media bridge (`edge-native.exe smtc`, or the PowerShell script `smtc.ps1` when the exe isn't there or can't be used), the audio bridge (`edge-native.exe audio`, or `audio.ps1` in the same way) and the PowerShell script `uia.ps1`. So are the App Launcher's bridge (`edge-native.exe launcher`, or `launcher.ps1` in the same way), the Teams bridge (`edge-native.exe teams`, or `teams-uia.ps1` in the same way) and the [sleep cover](#edge-sleep-cover). That way, a slow library browse can't freeze now-playing or the visualizer.

- **Startup and restarts:** the "Edge Widget Helpers" scheduled task (`watchdog.js` here, registered by `install-watchdog.ps1`, or by the installed app) starts this at login and checks it every 5 minutes. It restarts the helper if the process is gone or no widget answers. If only some don't answer, it names them in `watchdog.log` and leaves the helper running.
- **If one widget breaks:** if a widget fails to start or throws an error, it's logged in `edge-helper.log` (naming which widget) and the others keep running. Too many errors in a minute makes the helper exit, so the watchdog restarts it cleanly.
- **Run by hand:** `node index.js`, or `start-hidden.vbs` for no window.
- **Each helper still runs on its own:** `node index.js` in its own folder, which is handy for debugging one widget. Stop the combined helper first, or that widget will find its port in use.

The per-widget `install-startup.ps1` scripts are no longer needed. The scheduled task replaces them.

## Edge sleep cover
A full-screen, heavily dimmed wallpaper over the Xeneon Edge, with a faint centered clock. It covers whatever is on the Edge, without changing the Edge's brightness. The Edge dashboard asks `/sleep/status` twice a second and stays behind the cover while it is on.

**Turning it on and off:**
- **Deck widget (Edge dashboard):** a button with the **Edge sleep cover** action. It calls `/sleep/toggle` directly, so no hotkey is needed.
- **Stream Deck "Hotkey" action:** set it to **Ctrl+Alt+Shift+F10**. The same key toggles it on and off.
- **Stream Deck "System › Open" action:** point it at `edge-helper\sleep-toggle.vbs`. It runs with no window.
- **Anything else:** `http://localhost:6792/sleep/toggle` (also `/sleep`, `/wake`, `/sleep/status`).
- **Waking it:** tap the Edge, or toggle again.

**Settings:** `sleep.json` in this folder is picked up as soon as you save it:

| Key | Default | Meaning |
|---|---|---|
| `hotkey` | `ctrl+alt+shift+f10` | Any ctrl/alt/shift/win + letter, digit or F-key. `""` for no hotkey. It's global, so it takes the key away from every other app; Ctrl+Alt+Shift+F10 is also the WoW `/readycheck` bind in `wow-streamdeck/SETUP.txt`, so set it to `""` if you use the Deck. |
| `wallpaper` | `""` | Empty means your desktop wallpaper. Or a full path to any image (it's cropped to fill the Edge). |
| `dim` | `0.88` | 0 is the image at full brightness, 1 is solid black. |
| `clock` | `true` | Faint time and date. It moves a few pixels each minute. |
| `tapToWake` | `true` | Tapping the Edge wakes it. |
| `screenWidth` / `screenHeight` | `2560` / `720` | How the Edge's screen is recognized. |
| `native` | `true` | `false` has the PowerShell script draw the cover (see below). Not in the file by default. Unlike the other keys, it counts from the helper's next start. |

**What draws it:** `edge-native.exe` (`edge-native sleep`), a small native program (source in `../edge-native`), or the PowerShell script `sleep.ps1` where the exe isn't there or won't run. The cover looks the same with both. `system.log` says which: `Started sleep cover (pid ...) via edge-native` or `via powershell`. The system module restarts it if it ever exits.
- The exe takes about 2 MB of memory, and about 10 while the cover is on. The script takes 65 to 80.
- The exe reads the wallpaper when the cover goes on, so a wallpaper you changed in the meantime is the one you see. If it can't be used, `system.log` says why at that moment, and the cover is a dark gradient.
- The installed Edge Dashboard ships the exe. A git checkout without it uses the script automatically; to get the exe there too, run `cargo build --release` in `edge-native/` (needs [Rust](https://rustup.rs)).
- To force the script, add `"native": false` to `sleep.json` and restart the helper.
