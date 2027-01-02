# Teams widget for Xeneon Edge

<img src="../docs/screenshots/teams.png" alt="Teams widget in a meeting: the status on top, then Mute, Camera, Raise hand and Leave, a row of reactions, and Blur, Share and Chat" width="520">

Meeting controls for Microsoft Teams (the new Teams app) on the Edge. You don't need to sign in or get IT approval.

`helper/` serves the widget on `ws://localhost:6793` and runs inside the combined Edge helper (`../edge-helper`). It gets meeting state in one of two ways:

1. **UI Automation** (the Teams bridge). This is what your PC uses.
   - **Reading:** it finds the Teams meeting window and reads its buttons: `microphone-button`, `video-button`, `share-button`, `chat-button`, `reaction-menu-button`, `hangup-button`. For example, "Unmute mic" means you're muted.
   - **Pressing:** it presses those buttons directly. It sends no keystrokes and doesn't ask for the focus. Share, Chat and React can only be opened and closed in Teams, so that is how they're pressed. Whether Teams brings its meeting window to the front when a button is pressed this way hasn't been checked: a test page in Edge, which shows pages with the same engine as Teams, does.
   - **Reactions and the hand:** a reaction opens Teams' reactions menu and presses the reaction in it. The Raise hand button (`raisehands-button`) is inside that menu too, so raising your hand works the same way. Reactions are found by Teams' ids for them (`like-button`, `heart-button` and so on). A name is only tried when no reaction showed up by its id in the 2.5 seconds the menu is given, and then only for something that wasn't in the window before the menu was asked for: other things in a meeting window are named "Like" too. With `edge-native.exe`, a reaction or the hand is pressed in the menu as it is when the menu is already open. Not with the script: it says "Not in a meeting" while the menu is open, and the widget's buttons do nothing then.
   - **Is my hand up?** Teams only shows that inside the reactions menu. The widget shows the hand as raised after it raised it itself, and as lowered after it lowered it. If you raise or lower your hand in Teams, the widget doesn't see it: its next press then does the opposite of what the widget shows, and after that the widget is right again. What the widget remembers is lost when the meeting ends, and also when the reactions menu or the share tray stays open for more than 60 seconds, because the widget then says "Not in a meeting": the hand shows as lowered after that. This needs `edge-native.exe`: with the script the hand always shows as lowered.
   - **Meeting name:** it shows the meeting's name from the window title.
   - **Limits:** Background blur isn't a button in Teams, so it's hidden in this mode.
   - **What runs it:** `edge-native.exe` (`edge-native teams`), a small native program, or the PowerShell script `helper/teams-uia.ps1` where the exe isn't there. See [The Teams bridge](#the-teams-bridge).
2. **Teams' third-party app API** (`ws://127.0.0.1:8124`). It's used automatically if Teams ever offers it. On this PC, Teams never opens it, and the **Manage API** setting doesn't show up.

`widget/` is the iCUE widget.

## What it shows
| Size | Layout |
|---|---|
| **S** | Status, plus icon-only Mute / Camera / Raise hand / Leave. |
| **M** | Status, a 2×2 grid of big buttons, reactions, then Blur / Share / Chat. |
| **L / XL** | Status, the four big buttons, and reactions plus extras on the right. |

- Buttons turn red when you're muted or your camera is off, and purple when your hand is raised.
- Recording and Sharing tags appear when they're on.
- The Chat button gets a dot when you have unread messages.
- **Leave takes two taps:** the first arms it (it pulses red), the second leaves.
- Outside a meeting everything is greyed out and the widget says "Not in a meeting".

## Calendar (L and XL sizes)
The agenda column shows today's meetings, a countdown to the next one, and a **Join** button that opens the meeting in Teams. All-day events appear as chips. After the last meeting it shows tomorrow's. During a call it shrinks to just the current/next meeting. It's read through Microsoft Graph (`helper/graph.js`) and refreshes every 5 minutes. Turn it off with **Show calendar** in the widget settings.

### One-time setup: app registration (free, about 10 minutes)
1. Go to **https://entra.microsoft.com** and sign in with your **personal** Microsoft account. If it asks, create the free directory it offers.
2. Open **Applications → App registrations → New registration**.
   - **Name:** `Edge Widget`
   - **Supported account types:** *Accounts in any organizational directory and personal Microsoft accounts*
   - **Redirect URI:** leave it empty. Then click **Register**.
3. On the app's **Overview** page, copy the **Application (client) ID**.
4. Open **Authentication**, set **Allow public client flows** to **Yes**, and click **Save**.
5. Open **API permissions** and check that it lists `User.Read`. Add **Microsoft Graph → Delegated → Calendars.Read**. Don't click "Grant admin consent".
6. Paste the ID into `helper/graph.json`: `{ "clientId": "…", "tenant": "common" }`. The helper re-reads it, so you don't need to restart.

### Signing in
1. Tap **Sign in** on the widget.
2. A browser opens on your PC at microsoft.com/devicelogin, and the code is copied to your clipboard. The code also shows on the widget.
3. Paste the code and sign in.
4. To add a second account (e.g. work + personal), tap **+** next to the date.

- **Work accounts:** if you see **"Need admin approval"**, your company blocks users from approving apps. Only IT can allow it.
- **Your sign-in:** the refresh token is stored in `helper/graph-accounts.json`, so keep that file private. To sign out an account, delete it from that file, or delete the whole file.
- **Logs:** `helper.log` shows sign-in and refresh problems (`Graph …` lines).

## The Teams bridge
The Teams bridge is the process that reads the meeting window and presses its buttons. It's `edge-native.exe` (source in `../edge-native`), or the PowerShell script `helper/teams-uia.ps1`. Both press the same buttons in the same way. The exe takes about 3 MB of memory where PowerShell took 75 to 140, and a press reaches Teams right away instead of up to half a second later. `helper/helper.log` says which one runs: `Started Teams bridge (pid ...) via edge-native` or `via powershell`.
- The exe does three things better than the script:
  - It shows a meeting a few seconds after you join. With the script that can take up to 30 seconds.
  - It keeps showing the meeting while Teams' reactions menu or share tray is open. Teams takes its other buttons away for that time, and with the script the widget says "Not in a meeting" for up to 30 seconds after each reaction. The exe waits up to 60 seconds for the buttons to come back. In that time the widget shows the meeting as it was, and Mute, Camera and the rest do nothing until the menu or tray is closed.
  - It remembers whether it raised your hand (see above).
- The installed Edge Dashboard ships the exe. A git checkout without it uses `helper/teams-uia.ps1` automatically; to get the exe there too, run `cargo build --release` in `edge-native/` (needs [Rust](https://rustup.rs)).
- If the exe won't start, or stops within 10 seconds three times in a row, the helper switches to the script by itself and says so in the log. It tries the exe again the next time the helper starts.
- To force the script, put `{ "native": false }` in `helper/config.json` (the file is optional; create it if it isn't there) and restart the helper.

## First-time pairing
Only needed if Teams' API is ever available: press a button during a meeting and click **Allow** in Teams. The UI Automation mode needs no pairing.

## Troubleshooting
- Look at `helper\helper.log`.
- **Nothing happens in a meeting:** the log shows `Meeting window found: …` once a meeting window is open, and `Action (uia): …` when a button is pressed. A meeting that starts in a Teams window that was already open (the screen before you join is one) takes a few seconds to be found with the exe, and up to 30 seconds with the script.
- **The Teams bridge keeps restarting:** the log shows `Teams bridge exited (code …), restarting in 3s`. Set `"native": false` (see [The Teams bridge](#the-teams-bridge)) to run the script instead.
- **A button does nothing while Teams' reactions menu or share tray is open:** the meeting window has no other buttons then, and the log says `uia: no '…' button in the meeting window`. Close the menu or the tray in Teams. With `edge-native.exe`, reactions and the hand do work while the reactions menu is open.
- **The widget doesn't react after a Teams update:** Teams may have renamed its buttons. The log line `uia: no '…' button` says which one.
