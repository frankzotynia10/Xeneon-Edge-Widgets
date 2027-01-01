# Apple Music widget for Xeneon Edge

![Apple Music widget: album art, song title, artist and album, a seek bar, a favorite star, play/pause and visualizer bars](../docs/screenshots/apple-music.png)

> **Now runs inside the combined Edge helper** (`../edge-helper`), which a scheduled task keeps running. The installed Edge Dashboard sets that up for you.

Two parts:
- `helper/`: a small Node script that serves Apple Music to the widget on `ws://localhost:6790`. You don't need an Apple account or API key. It talks to apple-music-rust itself (see below), and runs three hidden bridges:
  - The media bridge reads now playing (title, artwork, progress) from Windows' media controls. It's `edge-native.exe`, a small native program, or the PowerShell script `smtc.ps1` where the exe isn't there.
  - `uia.ps1` (PowerShell) controls Apple Music through Windows UI Automation, the accessibility API screen readers use. This covers favorite, shuffle, repeat, seeking and the library browser. It doesn't move your mouse or type.
  - The audio bridge captures what Windows is playing for the visualizer and sets Apple Music's volume in the Windows volume mixer. It's `edge-native.exe` as well, or the PowerShell script `audio.ps1` where the exe isn't there.
- `widget/`: the iCUE widget.

Works with the Apple Music app from the Microsoft Store.

It also partly works with [apple-music-rust](https://github.com/cheditx/apple-music-rust):
- **Works:** now playing, play/pause, previous/next, seeking, the visualizer and volume.
- **Shuffle and repeat** work from apple-music-rust 0.2.9, which offers them through Windows' media controls. With an older version the two buttons don't show.
- **Favorite (the star) and playlists** need apple-music-rust 0.3.1 or newer, with **Settings > Integrations > Allow Other Programs** turned on in it. It's off by default.
  - The library lists your playlists, without the smart ones, and plays or shuffles one.
  - While the setting is on, any program of the same Windows user can do the same: there is no password.
  - This follows the project's documentation and source. It has not been tried with the real app yet.
- **Doesn't work:** seeing the songs in a playlist, playing one song from it, the Songs list and search. apple-music-rust doesn't offer these to other programs.
- **Close Apple's app first.** With both open, the widget shows whichever Windows lists first.
- **Leave its Bit-perfect setting off** if you want the visualizer. It takes the sound card for itself, so there is nothing to capture.
- **Keep `apple-music-rust` in the file name.** That's how the helper finds it.

## What's on the widget
- **Now playing:** artwork with a blurred background, title, artist and album. Tap or drag the progress bar to seek. Below that are favorite (star), previous, play/pause, next and a volume slider for Apple Music only (large sizes only).
- **Visualizer:** bars along the bottom driven by the real audio. They only move while Apple Music is making sound.
- **Swipe gestures** (the small size has no previous/next buttons, so swipe there):
  - On now playing: swipe left for next, right for the previous track, up to open the library, down to play/pause.
  - In the library: swipe right to go back (out of a playlist, or close the library), or swipe down on the header to close it.
- **Library:** tap the list button in the top-right corner, or swipe up.
  - **Songs:** your whole library.
  - **Favorites:** your Favorite Songs playlist.
  - **Playlists:** tap one to open it; ▶ plays it and the shuffle icon shuffles it.
  - **Search:** searches the whole Apple Music catalog.
  - **Shuffle and repeat:** the two buttons at the bottom of the left column. Repeat goes off, all, one. They only show for a player that offers them.
  - On any song: tap the row or ▶ to play it, or tap **+** to add it to the queue. The bar at the bottom is a mini player.

## Good to know
- **Apple Music must be open.** Minimized is fine, but not closed to the tray. The library uses Apple Music's own window, so browsing or searching from the widget also changes what that window shows.
- **Speed:** opening Songs takes a few seconds the first time (about 2 s per 1,000 songs). Playing a song takes about a second.
- **Artwork in lists:**
  - It comes from Apple's public iTunes Search API, which receives the artist and album names.
  - It's cached in `helper\art-cache`.
  - Apple allows about 20 lookups a minute, so new lists fill in gradually.
  - Set `"artworkLookup": false` in `config.json` to turn this off; rows then show a colored letter instead.
- **Now-playing artwork** comes from the player. If none arrives within 3 seconds, the helper looks the song up in the same iTunes API, sending the artist and title. `"artworkLookup": false` turns that off too.
- Apple Music updates can rename buttons inside the app. If the star or the library stop working after an update, look for `controls:` lines in `helper.log`.

## 1. Helper
The installed Edge Dashboard already runs it, so there's nothing to do. From the repo, it requires Node 18+ (`node -v`):

```powershell
cd helper
npm install
node index.js        # first run in a visible window
```
You should see `Now playing: ...` once Apple Music is playing. Then press Ctrl+C. The [combined Edge helper](../edge-helper/README.md) runs it at login from then on. Logs go to `helper\helper.log`.

`config.json` is optional; copy `config.example.json` to start. It holds the port, `bars` (visualizer bar count), `artworkLookup`, `appMatch` (the players to show: names to look for in the Windows media app ID, separated by `|`) and `native`.

The media bridge and the audio bridge are `edge-native.exe` (source in `../edge-native`). The media bridge takes a few MB of memory where PowerShell took about 100, and it hears about changes from Windows instead of asking several times a second. The audio bridge stops capturing sound while no widget shows the visualizer. `helper.log` says which one runs: `Started media bridge (pid ...) via edge-native` or `via powershell`, and the same for `Started audio bridge`.
- The installed Edge Dashboard ships the exe. A git checkout without it uses `helper/smtc.ps1` and `helper/audio.ps1` automatically; to get the exe there too, run `cargo build --release` in `edge-native/` (needs [Rust](https://rustup.rs)).
- If the exe can't start a bridge, or stops three times in a row within 10 seconds of starting, the script takes over that bridge until the helper restarts.
- To force the scripts, set `"native": false` in `config.json`.
- An `appMatch` written as a regex keeps using the scripts, because only the scripts read it as one. The exe gets plain names: letters, digits, spaces, `-` and `_`, separated by `|`.
- The exe draws 1 to 256 `bars`. Any other value keeps the audio bridge on its script.

## 2. Widget
1. `apple-music.icuewidget` is already built. To rebuild after edits, run `icuewidget package widget`.
2. Double-click `apple-music.icuewidget` to import it, then add **Apple Music** to the Edge in iCUE. If you already have it, importing again updates it.
3. When iCUE asks, allow the `localhost:6790` network permission.

Settings in iCUE: accent color, blurred background, show album name, round artwork (spins while playing), visualizer bars, star color (under Custom style) and swipe gestures.

## Troubleshooting
- **"Helper not running":** check `helper.log`. If it shows `Rejected widget connection from origin ...`, set `"allowAnyOrigin": true` in `config.json` and restart the helper.
- **Star greyed out:** the Apple Music window isn't available. Open Apple Music.
- **No volume slider:** Apple Music hasn't played anything since it launched.
- **Library says it couldn't find something:** Apple Music changed screens underneath it. Tap the section again.
