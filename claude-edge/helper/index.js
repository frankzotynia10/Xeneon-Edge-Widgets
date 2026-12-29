// Claude Code status for the Xeneon Edge, on http://127.0.0.1:6795.
//   POST /event   from Claude Code's hooks (claude-edge/hook.js): a session started, got a prompt,
//                 needs you, finished or ended. Needs the header x-claude-edge: 1 and no browser Origin.
//   POST /live    from the Claude Code plugin (claude-edge/plugin), same rules: usage limits, context, steps, agents.
//   GET  /events  server-sent events for the widget: { sessions: [...], limits: [...] } whenever something changes.
// Nothing is saved to disk; a restart forgets the sessions until they send their next event.
'use strict';
const HOSTED = require.main !== module;

const fs = require('fs');
const path = require('path');
const http = require('http');
const os = require('os');

const PORT = 6795;
const LOG_PATH = path.join(__dirname, 'helper.log');
const FORGET_AFTER = 12 * 3600e3;   // a session we haven't heard from in 12 hours is gone
const LIVE_FOR = 90e3;              // the plugin reports at least every 30 seconds; older than this is stale
// Sessions from another Windows user on this PC (Claude started with "Run as") get that user's name as a label.
const ME = (() => { try { return os.userInfo().username.toLowerCase(); } catch { return ''; } })();

function log(...args) {
  const line = `[${new Date().toISOString()}] ${args.join(' ')}`;
  if (!HOSTED) console.log(line);
  try {
    if (fs.existsSync(LOG_PATH) && fs.statSync(LOG_PATH).size > 300_000) fs.renameSync(LOG_PATH, LOG_PATH + '.old');
    fs.appendFileSync(LOG_PATH, line + '\n');
  } catch { /* ignore */ }
}

// id -> { id, project, title, account, state: 'idle'|'working'|'waiting'|'done', since, seen, task, message, transcript }
const sessions = new Map();

// What the plugin adds, kept apart from the sessions so the widget works the same without it.
const live = new Map();     // session id -> { at, context, steps, agents }
const machines = new Set(); // names of other machines that have reported (see onRemote)
const limits = new Map();   // account ('' is you) -> Map(kind -> { kind, percent, resetsAt, at })

// "C:\dev\app\.claude\worktrees\fix-login" -> "app · fix-login"
function projectName(cwd) {
  const parts = String(cwd || '').split(/[\\/]+/).filter(Boolean);
  const wt = parts.lastIndexOf('worktrees');
  if (wt > 1 && parts[wt - 1] === '.claude' && parts[wt + 1]) return `${parts[wt - 2]} · ${parts[wt + 1]}`;
  return parts[parts.length - 1] || 'Claude';
}
// The session's name as the app shows it: a title you gave it, else the one Claude Code wrote.
// Both are lines in the transcript, so only its tail is read, and only when the file changed.
function readTitle(s) {
  if (!s.transcript) return;
  try {
    const st = fs.statSync(s.transcript);
    if (st.mtimeMs === s.titleChecked) return;
    s.titleChecked = st.mtimeMs;
    const len = Math.min(st.size, 512 * 1024), buf = Buffer.alloc(len);
    const fd = fs.openSync(s.transcript, 'r');
    try { fs.readSync(fd, buf, 0, len, st.size - len); } finally { fs.closeSync(fd); }
    const tail = buf.toString('utf8');
    const last = re => { let m, v; while ((m = re.exec(tail))) v = m[1]; return v; };
    const t = last(/"type":"custom-title","customTitle":("(?:[^"\\]|\\.)*")/g) || last(/"type":"ai-title","aiTitle":("(?:[^"\\]|\\.)*")/g);
    if (t) { const v = oneLine(JSON.parse(t), 80); if (v !== s.title) { s.title = v; return true; } }
  } catch { /* gone or unreadable */ }
}
// A wrapped Claude Code 2.0 prompt (from an older hook.js) says nothing useful.
const promptText = p => /^\s*(@"|<[a-z])/i.test(String(p || '')) ? '' : p;
const oneLine = (s, n) => { const t = String(s || '').replace(/\s+/g, ' ').trim(); return t.length > n ? t.slice(0, n - 1) + '…' : t; };

const accountOf = user => user.toLowerCase() === ME ? '' : oneLine(user, 24);
const percent = n => typeof n === 'number' && isFinite(n) ? Math.max(0, Math.min(100, Math.round(n))) : undefined;
const count = n => Number.isInteger(n) && n > 0 ? n : 0;

// A session on another machine, through the SSH tunnel (connect-machine.ps1). There is no hook there and its
// transcript can't be read from here, so the plugin says it all. Returns false when there's nothing more to take in.
function onRemote(id, r) {
  let s = sessions.get(id);
  if (s && !s.remote) return false;   // a session of this PC: not another machine's to report
  if (r.ended) { sessions.delete(id); live.delete(id); return false; }
  const now = Date.now();
  if (!s) { s = { id, remote: true, state: '', since: now }; sessions.set(id, s); }
  s.seen = now;
  s.account = oneLine(r.host, 24) || 'remote';
  machines.add(s.account);
  s.project = projectName(r.cwd);
  s.title = oneLine(r.title, 80);
  s.task = oneLine(promptText(r.task), 90);
  const state = ['working', 'waiting', 'done'].includes(r.state) ? r.state : 'idle';
  if (state !== s.state) { s.state = state; s.since = now; }
  s.message = state === 'waiting' ? (r.waitingFor === 'input needed' ? 'Has a question for you' : r.waitingFor === 'dialog open' ? 'A dialog is open' : 'Needs your OK')
    : state === 'working' ? oneLine(promptText(r.message), 90) : '';
  return true;
}

// Another machine signed in to your own account reports your own limits: the weekly window then resets at the same moment.
const sameWindow = (a, b) => !!(a && b && a.resetsAt && b.resetsAt && Math.abs(a.resetsAt - b.resetsAt) < 5 * 60e3);
function limitGroups(shown) {
  const groups = new Map();
  const mine = limits.get('');
  for (const [name, own] of limits) {
    if (!shown.has(name)) continue;
    const isMine = name === '' || (machines.has(name) && mine && sameWindow(own.get('seven_day'), mine.get('seven_day')));
    const key = isMine ? '' : name;
    const into = groups.get(key) || new Map(isMine ? mine : []);
    for (const [kind, w] of own) if (!into.has(kind) || into.get(kind).at < w.at) into.set(kind, w);
    groups.set(key, into);
  }
  return groups;
}

// Returns true when something the widget shows changed.
function onLive(e) {
  const id = e && typeof e.session_id === 'string' && e.session_id.slice(0, 80);
  if (!id) return false;
  const before = snapshot(0);
  const remote = e.remote && typeof e.remote === 'object' ? e.remote : null;
  if (remote && !onRemote(id, remote)) return snapshot(0) !== before;
  const st = e.steps || {};
  live.set(id, {
    at: Date.now(),
    context: percent(e.context),
    steps: count(st.total) ? { done: Math.min(count(st.done), st.total), total: st.total, now: oneLine(st.now, 90) } : undefined,
    agents: (Array.isArray(e.agents) ? e.agents : []).filter(a => a && typeof a === 'object').slice(0, 20)
      .map(a => ({ name: oneLine(a.name, 60) || 'Agent', doing: oneLine(a.doing, 90), since: Number(a.since) || Date.now() })),
  });
  // Every session of an account reports the same limits, but an idle one still has old numbers: the newest reading wins.
  const from = remote ? oneLine(remote.host, 24) || 'remote' : typeof e.user === 'string' && e.user ? accountOf(e.user) : null;
  if (from !== null && Array.isArray(e.limits) && Number(e.limitsAt) > 0) {
    const account = from, at = Number(e.limitsAt);
    const own = limits.get(account) || new Map();
    for (const l of e.limits) {
      if (!l || (l.kind !== 'five_hour' && l.kind !== 'seven_day') || percent(l.percentUsed) === undefined) continue;
      const old = own.get(l.kind);
      if (old && old.at > at) continue;
      own.set(l.kind, { kind: l.kind, percent: percent(l.percentUsed), resetsAt: Date.parse(l.resetsAt) || 0, at });
    }
    if (own.size) limits.set(account, own);
  }
  return snapshot(0) !== before;
}

function onEvent(e) {
  const id = typeof e.session_id === 'string' && e.session_id.slice(0, 80);
  const ev = e.hook_event_name;
  if (!id || typeof ev !== 'string') return false;
  const now = Date.now();
  if (ev === 'SessionEnd') { sessions.delete(id); live.delete(id); return true; }
  let s = sessions.get(id);
  if (!s) { s = { id, state: 'idle', since: now, task: '', message: '' }; sessions.set(id, s); }
  s.seen = now;
  if (e.cwd) s.project = projectName(e.cwd);
  if (typeof e.user === 'string' && e.user) s.account = accountOf(e.user);
  if (typeof e.transcript_path === 'string') s.transcript = e.transcript_path;
  const set = (state, message = '') => { if (s.state !== state) s.since = now; s.state = state; s.message = message; };
  switch (ev) {
    case 'SessionStart': if (s.state !== 'working') set('idle'); break;
    case 'UserPromptSubmit':
      // The first prompt names the session; later ones are shown while it works on them.
      // Claude Code's own messages (a background task finished) show while it works but don't name the session.
      if (!s.task && !e.prompt_auto) s.task = oneLine(promptText(e.prompt), 90);
      set('working', oneLine(promptText(e.prompt), 90));
      break;
    case 'Notification': {
      const msg = oneLine(e.message, 90);
      // "Claude is waiting for your input" comes a minute after it finished: still just "your turn".
      if (e.notification_type === 'idle_prompt' || /waiting for your input/i.test(msg)) { if (s.state !== 'done') set('done'); }
      else set('waiting', msg || 'Needs your OK');
      break;
    }
    case 'Stop': set('done'); break;
    default: return false;
  }
  readTitle(s);
  return true;
}

// While a session waits on you, its transcript changing means you answered and it's working again.
function checkWaiting() {
  let changed = false;
  for (const [id, l] of live) if (Date.now() - l.at > LIVE_FOR) {
    live.delete(id); changed = true;
    if ((sessions.get(id) || {}).remote) sessions.delete(id);   // the tunnel or that machine is gone
  }
  for (const s of sessions.values()) {
    if (Date.now() - s.seen > FORGET_AFTER) { sessions.delete(s.id); changed = true; continue; }
    if (readTitle(s)) changed = true;
    if (s.state !== 'waiting' || !s.transcript) continue;
    try {
      if (fs.statSync(s.transcript).mtimeMs > s.since + 1500) { s.state = 'working'; s.since = Date.now(); s.message = ''; changed = true; }
    } catch { /* gone */ }
  }
  if (changed) broadcast();
}

// ---------- server ----------
const clients = new Set();
function liveOf(id) { const { context, steps, agents } = live.get(id) || {}; return { context, steps, agents }; }
function snapshot(now = Date.now()) {
  const order = { waiting: 0, working: 1, done: 2, idle: 3 };
  const list = [...sessions.values()]
    .sort((a, b) => order[a.state] - order[b.state] || b.since - a.since)
    .map(({ id, project, title, account, state, since, task, message }) => ({ id: id.slice(0, 8), project: project || 'Claude', title: title || '', account: account || '', state, since, task, message, ...liveOf(id) }));
  // Limits only of accounts that have a session here.
  const shown = new Set([...sessions.values()].map(s => s.account || ''));
  const lims = [...limitGroups(shown)].sort(([a], [b]) => a < b ? -1 : 1)
    .map(([account, own]) => ({ account, windows: ['five_hour', 'seven_day'].filter(k => own.has(k)).map(k => { const { kind, percent, resetsAt } = own.get(k); return { kind, percent, resetsAt }; }) }));
  return JSON.stringify({ now, sessions: list, limits: lims });
}
function broadcast() { const d = `data: ${snapshot()}\n\n`; for (const res of clients) res.write(d); }

// Widgets load from 127.0.0.1 pages (the dashboard) or iCUE (no web origin). Websites are refused.
const pageOrigin = o => !o || o === 'null' || !/^https?:\/\//i.test(o) || /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/i.test(o);

function handle(req, res) {
  const origin = req.headers.origin;
  const url = (req.url || '').split('?')[0];
  if (req.method === 'POST' && (url === '/event' || url === '/live')) {
    // Only the hook script and the plugin: browsers always send an Origin on POST and can't add this header without a preflight.
    if (origin || req.headers['x-claude-edge'] !== '1') { res.writeHead(403); return res.end(); }
    let body = '';
    req.on('data', c => { body += c; if (body.length > 200_000) req.destroy(); });
    req.on('end', () => {
      let e; try { e = JSON.parse(body); } catch { res.writeHead(400); return res.end(); }
      if (!e || typeof e !== 'object') { res.writeHead(400); return res.end(); }
      if ((url === '/live' ? onLive : onEvent)(e)) broadcast();
      res.writeHead(204); res.end();
    });
    return;
  }
  if (!pageOrigin(origin)) { res.writeHead(403); return res.end(); }
  const cors = origin ? { 'access-control-allow-origin': origin, vary: 'origin' } : {};
  if (req.method === 'GET' && url === '/events') {
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive', ...cors });
    res.write(`retry: 3000\ndata: ${snapshot()}\n\n`);
    clients.add(res);
    req.on('close', () => clients.delete(res));
    return;
  }
  if (req.method === 'GET' && url === '/state') { res.writeHead(200, { 'content-type': 'application/json', ...cors }); return res.end(snapshot()); }
  res.writeHead(200, { 'content-type': 'text/plain' }); res.end('claude-edge helper ok');
}

const servers = [];
for (const host of ['127.0.0.1', '::1']) {
  const srv = http.createServer(handle);
  srv.on('error', e => {
    if (e.code === 'EADDRINUSE') { log(`Port ${PORT} on ${host} already in use`); if (!HOSTED) process.exit(0); return; }
    if (e.code === 'EADDRNOTAVAIL' || e.code === 'EAFNOSUPPORT') return;
    log('Server error:', e.message);
  });
  srv.listen(PORT, host);
  servers.push(srv);
}
const timer = setInterval(checkWaiting, 2000);
// Keep the event streams alive through anything that drops idle connections.
const ping = setInterval(() => { for (const res of clients) res.write(': ping\n\n'); }, 25_000);
log(`Claude status helper on ${PORT}`);

module.exports = {
  stop() { clearInterval(timer); clearInterval(ping); for (const res of clients) res.end(); for (const s of servers) s.close(); },
  _onEvent: onEvent, _onLive: onLive, _check: checkWaiting, _snapshot: snapshot,
};
