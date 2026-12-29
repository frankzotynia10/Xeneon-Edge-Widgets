# Claude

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
The widget is fed by a Claude Code hook. The easy way to add it:

```powershell
node claude-edge\install-hooks.js
```

It adds the hooks to `%USERPROFILE%\.claude\settings.json` and keeps everything else in that file (the old copy is saved as `settings.json.bak`). To take them out again, run it with `--remove`. Only Claude Code sessions started afterwards show up.

Or by hand: add this to `%USERPROFILE%\.claude\settings.json`, merging it with any `hooks` you already have:

```json
"hooks": {
  "SessionStart":     [{ "hooks": [{ "type": "command", "command": "node \"C:/Users/frank/dev/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "node \"C:/Users/frank/dev/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "Notification":     [{ "hooks": [{ "type": "command", "command": "node \"C:/Users/frank/dev/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "Stop":             [{ "hooks": [{ "type": "command", "command": "node \"C:/Users/frank/dev/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }],
  "SessionEnd":       [{ "hooks": [{ "type": "command", "command": "node \"C:/Users/frank/dev/xeneon-edge/claude-edge/hook.js\"", "timeout": 5 }] }]
}
```

Change the path if the repo lives somewhere else. Sessions started after the change show up. To turn it off, remove those lines.

### Another Windows user on this PC
If you also run Claude as another Windows user (started with "Run as"), their sessions can show too, with that user's name as a purple label on each row:

```powershell
node claude-edge\install-hooks.js --user claude
```

That user can't read this repo inside your profile, so the hook runs from a copy in `C:\ProgramData\claude-edge`. Run the command again after `hook.js` changes, to refresh the copy. `--user claude --remove` takes the hooks out of their settings again.

### Limits, context, steps and agents
These come from a small Claude Code plugin, next to the hook (keep both; without the plugin the widget just shows the sessions). It needs a recent Claude Code; it was built on 2.1.358.

```
claude plugin install edge-sessions --marketplace frankzotynia10/Xeneon-Edge-Widgets
```

Restart the Edge helper once after updating this repo, and open a new Claude session. If Claude also runs as another Windows user, run the same command as that user. Each user's limits are shown separately, and only while they have a session open.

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
