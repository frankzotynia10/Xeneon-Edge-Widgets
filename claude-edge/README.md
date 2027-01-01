# Claude

<img src="../docs/screenshots/claude.png" alt="Claude widget: usage limits in the header and five Claude Code sessions marked Needs you, Working, Your turn or Idle, with steps, context bars and running agents" width="520">

Your Claude Code sessions at a glance, so you can see from the Edge when one needs you.

| State | Means |
|---|---|
| **Needs you** (amber, pulsing) | It's waiting for your OK, for example to run a command. The line underneath says what for. |
| **Working** (spinning) | It's working on your last message. |
| **Your turn** (green) | It finished and is waiting for your next message. |
| **Idle** (gray) | The session is open but hasn't been given anything yet. |

- **Each row:** the session's title (the one the Claude app shows, read from its transcript), then the project folder (worktrees show as `repo · worktree`) and what it's on, and how long it's been in that state. A session with no title yet shows the folder and the first thing you asked.
- **Code 2.0 sessions:** messages that arrive wrapped in a `<wake …>` envelope (channels, threads), with or without uploaded `@"…\uploads\…"` files in front, show as just the text you wrote, or "📎 1 attachment". A `<task-notification>` (a background task finished) shows its one-line summary while the session works, and never becomes the session's name.
- **With the plugin** (see Setup): your 5-hour and weekly limits with the time until they reset, a thin bar for how full each session's context is, its steps (`3/7`) with the current one, and the agents it has running. Bars turn amber at 80% and red at 95%.
- **Order:** sessions that need you come first.
- **Sizes:** S shows 2 sessions, M about 6, and full width shows them in three columns. Anything that doesn't fit becomes "+N more".
- **Setting:** turn off "Show what each session is doing" to hide the prompt line.

## Setup
The widget is fed by a Claude Code hook. The easy way to add it, with the installed Edge Dashboard:

```powershell
cd $env:LOCALAPPDATA\EdgeDashboard
.\node\node.exe claude-edge\install-hooks.js
```

From a checkout of the repo, run `node claude-edge\install-hooks.js` in its folder. The other commands on this page also run from whichever of the two folders you use; without Node.js installed, write `.\node\node.exe` for `node`.

It adds the hooks to `%USERPROFILE%\.claude\settings.json` and keeps everything else in that file (the old copy is saved as `settings.json.bak`). To take them out again, run it with `--remove`. Only Claude Code sessions started afterwards show up.

Or by hand: add this to `%USERPROFILE%\.claude\settings.json`, merging it with any `hooks` you already have:

```json
"hooks": {
  "SessionStart":     [{ "hooks": [{ "type": "command", "command": "node \"C:/path/to/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "node \"C:/path/to/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "Notification":     [{ "hooks": [{ "type": "command", "command": "node \"C:/path/to/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "Stop":             [{ "hooks": [{ "type": "command", "command": "node \"C:/path/to/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "SessionEnd":       [{ "hooks": [{ "type": "command", "command": "node \"C:/path/to/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }]
}
```

Put in the real path. This way needs Node.js installed. Sessions started after the change show up. To turn it off, remove those lines.

### Another Windows user on this PC
If you also run Claude as another Windows user (started with "Run as"), their sessions can show too, with that user's name as a purple label on each row:

```powershell
node claude-edge\install-hooks.js --user claude
```

That user can't read this repo inside your profile, so the hook runs from a copy in `C:\ProgramData\claude-edge`. It needs Node.js installed for all users. Run the command again after `hook.js` changes, to refresh the copy. `--user claude --remove` takes the hooks out of their settings again.

### Limits, context, steps and agents
These come from a small Claude Code plugin, next to the hook (keep both; without the plugin the widget just shows the sessions). It needs a recent Claude Code; it was built on 2.1.358.

```
claude plugin install edge-sessions --marketplace frankzotynia10/Xeneon-Edge-Widgets
```

Then open a new Claude session. Updating the Edge Dashboard also updates the plugin for your own Windows user. Anywhere else (another Windows user, another machine), run `claude plugin marketplace update xeneon-edge-widgets` and then `claude plugin update edge-sessions@xeneon-edge-widgets`. If Claude also runs as another Windows user, run the same command as that user. Each user's limits are shown separately, and only while they have a session open.

### Sessions on another machine
Claude Code on another machine you can reach over SSH (Linux, Mac or Windows) can show here too, with the machine's name as a purple label. The PC keeps an SSH connection open that carries that machine's `localhost:6795` to the Edge helper, so nothing new listens on your network.

1. **On the other machine:** install the plugin (same command as above) and start new Claude sessions. No hook and no Node needed: there the plugin also reports the state, title and prompt.
   - **Windows only:** also add `"env": { "CLAUDE_EDGE_REMOTE": "1" }` to that machine's `%USERPROFILE%\.claude\settings.json`, before starting the sessions. It tells the plugin that this isn't the PC with the Edge. Don't set it on the PC itself.
2. **On the PC:**
   ```powershell
   powershell -ExecutionPolicy Bypass -File claude-edge\connect-machine.ps1 you@machine
   ```
   It checks that SSH signs in with a key and without a prompt (and says what to do if not), then adds a scheduled task that connects at login and reconnects by itself. `-Remove` after the name takes it out.

- **Limits:** if that machine uses the same Claude account as you (its weekly limit resets at the same moment), there's one set, with the newest numbers. Otherwise it gets its own.
- **Lost connection:** its sessions go away after 90 seconds and come back once it's connected again. If the PC lost power or network, the other machine can hold the old connection for a long time; `ClientAliveInterval 30` in its `/etc/ssh/sshd_config` (Windows: `C:\ProgramData\ssh\sshd_config`) prevents that.
- **Who can see it:** while connected, any program on that machine can read and post the widget's session list, including titles and the start of prompts. Only connect machines you trust.

## How it works
- **`hook.js`** gets each event from Claude Code and passes it to the Edge helper on `localhost:6795`.
  - It sends only the session ID, folder, event, the first 200 characters of your prompt, and the notification text.
  - It never prints anything, never fails Claude, and gives up after a second if the helper isn't running.
- **`helper/`** is the Edge helper's part. It keeps the sessions in memory only and streams them to the widget.
  - "Needs you" goes back to "Working" as soon as the session's transcript changes, which means you answered.
  - A session it hasn't heard from in 12 hours is dropped.
- **`plugin/`** adds what hooks don't report: limits, context, steps, and each running agent's description and current tool (file name, search text or description; for a command without one just the program, and for MCP tools just the tool's name). It changes nothing in your prompts or your agents'.
  - It reports on changes and every 30 seconds. After 90 seconds of silence the helper drops what it said.
- **Websites can't use it:** posting needs a header browsers can't send without asking, and requests from web pages are refused.

Tests: `node --test claude-edge/test/helper.test.js` and `claude plugin test claude-edge/plugin`.
