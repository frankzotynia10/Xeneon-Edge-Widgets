# README screenshots

The pictures in the READMEs, and the script that makes them. Each picture is the widget's real page from this repo, drawn by a headless browser with made-up data. No picture is drawn or edited by hand.

## Make them again
You need Node.js 22 or newer and Microsoft Edge. Nothing is installed and no admin rights are needed. From the repo's root:
```powershell
node docs\screenshots\make.js              # every picture
node docs\screenshots\make.js discord deck # only these
```
It takes about a minute and overwrites the PNGs in this folder. The Edge helper and the dashboard don't need to run, and a running one isn't disturbed: the script and its browser use ports 26800 to 26812 and 26900, on `127.0.0.1` only.

- `EDGE_EXE` picks another Chromium browser (`msedge.exe` or `chrome.exe`).
- `EDGE_SHOTS_TMP` picks the folder for the throwaway browser profile (the system temp folder otherwise). The profile is deleted afterwards.
- A line starting with `!` under a picture means a script error on the page, or a request to an address the script doesn't know. Check that picture.

After changing how a widget looks, run it again and commit the PNGs that changed.

## How a picture is made
1. `make.js` serves each widget's folder on its own port the way `edge-dashboard/server.js` does: `index.html` gets the settings and the dashboard's own `shim.js` at the end of `<head>`.
2. It adds one more script, `stand-ins.js`, at the start of `<head>`. That script replaces two things in the page:
   - `WebSocket`: a stand-in that hands the widget the sample state right after it connects, and answers the few requests the widgets send (Discord's channel list, the launcher's app list, Apple Music's visualizer).
   - `Date`: the clock stands still at the sample time (Tuesday 16 June 2026, 10:24), so the pictures come out the same on every run.
3. Headless Edge opens the page at the slot's real size and takes the picture 4 seconds after it has loaded. It is driven over its DevTools connection, with Node's built-in WebSocket.
4. Requests to addresses a widget has built in are answered with sample data, by telling the browser to fetch them from `make.js` instead:
   - `localhost:6792` (memory for the Sensor Box), `localhost:6794/icon/…` (App Launcher icons), `localhost:6795/events` (Claude), `localhost:6796/events` (Homelab)
   - Open-Meteo's geocoder and forecast (Weather)

   A page's request to anything else is refused, so no picture depends on the internet.
5. What the Edge dashboard's server normally answers comes from `make.js` too: `/api/sensors`, `/api/fps`, `/api/deck`, the Deck's button images (the real files in `deck-edge/icons`), and the Garmin widget's data URL.

Things to know about single pictures:
- **`dashboard.png`** is `edge-dashboard/dashboard.html` itself, with the "Main" page of `layout.example.json`, at 2560×720. The four widgets on it are the same pages as in their own pictures, in iframes.
- **App Launcher** uses `launcher-edge/widget-src/index.html` and its own `?apps=` preview switch. The built widget is made by `build.js` from the Start menu of the PC it runs on, and isn't in git.
- **Timer** has no helper. Its countdown is the value the widget itself saves in `localStorage`, put there before it starts.
- **Deck** shows a sample first profile, with the WoW profile from `deck.example.json` as the second one.
- Animations (the Claude spinner, the Teams recording dot) are caught wherever they are, so a picture can differ by a few pixels from run to run. The rest of what is drawn is the same every time.

## The sample data
All of it is in `samples.js`. Above each sample is the file and function whose output it copies, so its shape can be checked against the helper's code.

Keep it invented when you change it:
- no real people, user names, server or host names, addresses, messages or calendar entries
- no artwork that isn't ours: avatars, album art and app icons are drawn in `samples.js` as plain shapes, and Deck buttons use the images in this repo
- the weather is made up too; only the city's name is real

These files don't go into the installer (`installer/stage.js` skips `docs/`).
