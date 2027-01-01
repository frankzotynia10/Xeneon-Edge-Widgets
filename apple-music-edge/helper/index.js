// Apple Music helper for the Xeneon Edge widget.
// Reads the Apple Music session from Windows' media controls (via edge-native.exe, or smtc.ps1 without it)
// and serves now-playing state + controls to the iCUE widget on ws://localhost:6790.
'use strict';
// Runs standalone (`node index.js`) or loaded by the combined Edge helper (edge-helper/index.js).
const HOSTED = require.main !== module;


const fs = require('fs');
const path = require('path');
const http = require('http');
const net = require('net');
const readline = require('readline');
const { spawn } = require('child_process');
const { WebSocketServer } = require('ws');
const { mediaBridge, audioBridge, dropFailedWrites } = require('../../edge-helper/native.js');
const modes = require('../../edge-helper/modes.js');
const timeline = require('../../edge-helper/position.js');
const { rustApp } = require('./rust-app.js');

const DIR = __dirname;
const CONFIG_PATH = path.join(DIR, 'config.json');
const LOG_PATH = path.join(DIR, 'helper.log');

// ---------- logging ----------
function log(...args) {
  const line = `[${new Date().toISOString()}] ${args.map(a => (typeof a === 'string' ? a : JSON.stringify(a))).join(' ')}`;
  console.log(line);
  try {
    if (fs.existsSync(LOG_PATH) && fs.statSync(LOG_PATH).size > 1_000_000) fs.renameSync(LOG_PATH, LOG_PATH + '.old');
    fs.appendFileSync(LOG_PATH, line + '\n');
  } catch { /* ignore */ }
}

// ---------- config (optional) ----------
let config = {};
try { config = JSON.parse(fs.readFileSync(CONFIG_PATH, 'utf8')); } catch { /* defaults */ }
const PORT = config.port || 6790;
const APP_MATCH = config.appMatch || 'AppleMusic|iTunes|apple-music-rust';
// The visualizer and volume find the player by process name. An appMatch added in config.json counts there too.
const PROCESS_MATCH = `AppleMusic|AMPLibraryAgent|iTunes|apple-music-rust|${APP_MATCH}`;
let sessionApp = ''; // Windows' ID of the player being shown

// ---------- state pushed to the widget ----------
const state = {
  status: 'starting', // starting | idle (Apple Music not open) | ready
  title: '', artist: '', album: '',
  playing: false,
  canNext: false, canPrev: false,
  position: 0, duration: 0, positionAt: 0, // positionAt = ms timestamp when position was sampled
  trackKey: '',
  art: null,
  // ui: from the UI Automation bridge (uia.ps1). favorite: from there too, or from apple-music-rust (showPlayer)
  ui: false, favorite: null,
  // While the player shown is apple-music-rust: 'ready', or 'off' when it can't be reached. Not sent for another one.
  rustApp: undefined,
  // shuffle and repeat: from uia.ps1 for Apple's app, else from the media bridge when the player offers them
  // there (edge-helper/modes.js). The widget shows each only while it is available.
  shuffle: false, repeat: 'off', shuffleAvailable: false, repeatAvailable: false,
  // from the audio bridge (edge-native.exe audio, or audio.ps1)
  volume: 1, muted: false, volumeAvailable: false
};

// Apple Music for Windows puts "Artist — Album" in the artist field and leaves album empty.
function splitArtist(artist, album) {
  if (album || !artist) return { artist: artist || '', album: album || '' };
  const m = /^(.*?)\s+[—–]\s+(.*)$/.exec(artist);
  return m ? { artist: m[1], album: m[2] } : { artist, album: '' };
}

function snapshot() { return JSON.stringify({ type: 'state', state }); }

// ---------- shuffle and repeat (edge-helper/modes.js decides and keeps track) ----------
const modeControl = modes.controller({
  state,
  now: () => Date.now(),
  later: (fn, ms) => setTimeout(fn, ms),
  sendMedia: cmd => sendCommand(cmd),
  sendUi: request => { uiRequest(request).catch(() => {}); },
  broadcast: () => broadcast()
});

// ---------- apple-music-rust: its star and playlists (rust-app.js) ----------
const rust = rustApp({
  connect: net.connect, setTimeout, clearTimeout, log,
  changed: () => { if (showPlayer()) broadcastNow(); }
});
let uiFavorite = null;   // what uia.ps1 says about Apple's app

// Whether the star and the library are apple-music-rust's. The player shown decides; without one, Apple's app when its
// window is there.
function onRustApp() {
  if (state.status === 'ready') return /apple-music-rust/i.test(sessionApp);
  return !state.ui && rust.connected();
}

// Puts the star and the library of the player shown into `state`. True when that changed something.
function showPlayer() {
  const next = onRustApp()
    ? { favorite: rust.favorite(), rustApp: rust.connected() ? 'ready' : 'off' }
    : { favorite: uiFavorite, rustApp: undefined };
  const changed = Object.keys(next).some(k => state[k] !== next[k]);
  Object.assign(state, next);
  return changed;
}

// What the library asks for while apple-music-rust is shown.
async function rustBrowse(req, args) {
  if (req === 'playlists') return { playlists: await rust.playlists() };
  if (req === 'playAll') return rust.play(String(args.target), args.shuffle === true);
  throw new Error('apple-music-rust doesn\'t offer that to other programs');
}

// ---------- websocket server ----------
const wss = new WebSocketServer({ noServer: true });

function originAllowed(origin) {
  if (config.allowAnyOrigin) return true;
  if (!origin || origin === 'null') return true;
  return !/^https?:\/\//i.test(origin) || /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/i.test(origin);
}

function onUpgrade(req, socket, head) {
  const origin = req.headers.origin;
  if (!originAllowed(origin)) {
    log(`Rejected widget connection from origin ${origin} (set "allowAnyOrigin": true in config.json if this is the widget)`);
    socket.destroy();
    return;
  }
  wss.handleUpgrade(req, socket, head, ws => wss.emit('connection', ws, req));
}

const ACTIONS = { toggle: 'toggle', play: 'play', pause: 'pause', next: 'next', prev: 'prev' };
const BROWSE = new Set(['playlists', 'list', 'play', 'playAll', 'search']);

wss.on('connection', (ws, req) => {
  log(`Widget connected (origin: ${req.headers.origin || 'none'})`);
  ws.wantsVis = false;
  ws.send(snapshot());
  ws.on('message', raw => {
    let msg;
    try { msg = JSON.parse(raw); } catch { return; }
    const cmd = ACTIONS[msg.action];
    if (cmd) return sendCommand(cmd);
    switch (msg.action) {
      case 'shuffle':
      case 'repeat':
        return modeControl.tap(msg.action);
      case 'favorite':
        if (onRustApp()) return rust.tapFavorite();
        if (uiFavorite !== null) { uiFavorite = !uiFavorite; showPlayer(); broadcast(); }
        return uiRequest({ cmd: 'favorite' }).catch(() => {});
      case 'seek': {
        const pos = Number(msg.pos);
        if (!(pos >= 0)) return;
        state.position = pos; state.positionAt = Date.now(); broadcast();
        // Apple's own app is seeked through its window; other players take it from Windows' media controls.
        if (!/AppleMusic/i.test(sessionApp)) return sendCommand(`seek ${pos}`);
        return uiRequest({ cmd: 'seek', pos }).catch(e => log('seek failed:', e.message));
      }
      case 'volume': return setVolume(Number(msg.value));
      case 'mute': return audioSend(`mute ${msg.on ? 1 : 0}`);
      case 'vis': ws.wantsVis = !!msg.on; return updateVis();
      case 'art': return lookupArt(ws, msg.items || []);
      case 'browse': {
        if (!BROWSE.has(msg.req)) return;
        const { action, req: r, rid, rustApp: forRust, ...args } = msg;
        const onRust = onRustApp();
        // The widget says so when it asks apple-music-rust. An ID of one player means nothing to the other. Only a widget
        // from before this shows the error: a newer one drops what it asked of the player before.
        if (onRust !== !!forRust) return reply(ws, { type: 'browse', rid, req: r, ok: false, error: 'This widget needs an update for apple-music-rust' });
        if (r === 'play' || r === 'playAll') log(`Browse: ${r} ${args.title || args.target || ''} (${args.mode || ''})`);
        (onRust ? rustBrowse(r, args) : uiRequest({ cmd: r, ...args }, 60000))
          .then(data => reply(ws, { type: 'browse', rid, req: r, ok: true, data }))
          .catch(e => { log(`Browse ${r} failed:`, e.message); reply(ws, { type: 'browse', rid, req: r, ok: false, error: e.message }); });
      }
    }
  });
  ws.on('close', updateVis);
});

function reply(ws, obj) { if (ws.readyState === 1) ws.send(JSON.stringify(obj)); }

function broadcast() {
  const data = snapshot();
  for (const c of wss.clients) if (c.readyState === 1) c.send(data);
}

// The widget counts on from the position it is sent, so news about something else carries where the song is now.
function broadcastNow() {
  state.position = currentPosition();
  state.positionAt = Date.now();
  broadcast();
}

function startServers() {
  for (const host of ['127.0.0.1', '::1']) {
    const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/plain' }); res.end('apple-music-edge helper ok'); });
    srv.on('upgrade', onUpgrade);
    srv.on('error', e => {
      if (e.code === 'EADDRINUSE') { log(`Port ${PORT} on ${host} already in use - helper probably already running.${HOSTED ? '' : ' Exiting.'}`); if (!HOSTED) process.exit(0); return; }
      if (e.code === 'EADDRNOTAVAIL' || e.code === 'EAFNOSUPPORT') { log(`Skipping ${host}: ${e.code}`); return; }
      log('Server error:', e.message);
    });
    srv.listen(PORT, host, () => log(`Listening on ${host}:${PORT}`));
  }
}

// ---------- SMTC bridge (edge-native.exe when it's there, else the PowerShell script smtc.ps1) ----------
// mediaBridge (edge-helper/native.js) picks what runs it, starts it, and starts it again when it stops. This only
// hands it the real spawn and timer, and reads what a bridge that started says.
const bridge = mediaBridge({
  dir: DIR, native: config.native, appMatch: APP_MATCH, exists: fs.existsSync, log, stopping: () => stopping, spawn, setTimeout,
  started(child) {
    readline.createInterface({ input: child.stdout }).on('line', line => {
      let msg;
      try { msg = JSON.parse(line); } catch { return; }
      if (msg.type === 'state') onBridgeState(msg);
    });
    readline.createInterface({ input: child.stderr }).on('line', line => { if (line.trim()) log('bridge:', line.trim()); });
  }
});

// True when the line was written to the bridge.
function sendCommand(cmd) {
  const child = bridge.child();
  if (!child || !child.stdin.writable) return false;
  log(`Command: ${cmd}`);
  child.stdin.write(cmd + '\n');
  // Optimistic flip so the button reacts instantly; the next poll corrects it.
  if (cmd === 'toggle' && state.status === 'ready') {
    state.position = currentPosition();
    state.positionAt = Date.now();
    state.playing = !state.playing;
    broadcast();
  }
  return true;
}

function currentPosition() {
  if (!state.playing) return state.position;
  return Math.min(state.duration || Infinity, state.position + (Date.now() - state.positionAt) / 1000);
}

// Shuffle and repeat go into `state` first; when nothing else on the line is news, they are sent alone and the
// position the widget is counting from stays as it is.
function onBridgeState(s) { modeControl.onMedia(s, () => onTrackState(s)); }

let lastTimeline = null;   // the timeline on the state line before this one

// True when the widget was sent the new state.
function onTrackState(s) {
  const now = Date.now();
  const before = lastTimeline;
  lastTimeline = timeline.timelineOf(s);
  if (!s.active) {
    if (state.status === 'idle') return false;
    Object.assign(state, { status: 'idle', title: '', artist: '', album: '', playing: false, position: 0, duration: 0, positionAt: now, trackKey: '', art: null });
    showPlayer();
    log('Apple Music session gone');
    broadcast();
    return true;
  }
  sessionApp = s.app || '';
  const { artist, album } = splitArtist(s.artist, s.album);
  const playing = s.status === 'Playing';
  const expected = currentPosition();
  let changed = state.status !== 'ready' || s.trackKey !== state.trackKey || playing !== state.playing
    || s.title !== state.title || s.duration !== state.duration || s.canNext !== state.canNext || s.canPrev !== state.canPrev;
  // Only resend position when it drifts from what the widget is already extrapolating (e.g. a seek). A line
  // that repeats the timeline of the one before is no news about the position (see edge-helper/position.js).
  if (timeline.moved(s, before, expected)) changed = true;

  if (s.trackKey !== state.trackKey) log(`Now playing: ${s.title} — ${artist}${album ? ' (' + album + ')' : ''}`);
  if (s.art) { if (s.art !== state.art) changed = true; state.art = s.art; }
  else if (s.trackKey !== state.trackKey) {
    state.art = null;
    setTimeout(() => findCover(s.trackKey, s.title, artist), 3000);
  }

  Object.assign(state, {
    status: 'ready', title: s.title || '', artist, album, playing,
    canNext: !!s.canNext, canPrev: !!s.canPrev, duration: s.duration || 0, trackKey: s.trackKey
  });
  const other = showPlayer();
  if (changed) { state.position = s.position || 0; state.positionAt = now; broadcast(); }
  else if (other) broadcastNow();   // the same song, in the other player
  return changed || other;
}

// ---------- generic PowerShell child with auto-restart ----------
function startChild(name, script, args, onLine) {
  const child = { proc: null, send(line) { if (this.proc && this.proc.stdin.writable) this.proc.stdin.write(line + '\n'); } };
  const start = () => {
    const proc = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, script), ...args],
      { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
    child.proc = proc;
    // A line written just as the bridge stops must not end the helper (see dropFailedWrites). The exit below restarts it.
    dropFailedWrites(proc, e => log(`${name} bridge: a line written to it was lost:`, e.message));
    log(`Started ${name} bridge (pid ${proc.pid})`);
    readline.createInterface({ input: proc.stdout }).on('line', onLine);
    readline.createInterface({ input: proc.stderr }).on('line', line => { if (line.trim()) log(`${name}:`, line.trim()); });
    proc.on('error', e => log(`${name} bridge failed to launch:`, e.message));
    proc.on('exit', code => {
      child.proc = null;
      if (stopping) return;
      log(`${name} bridge exited (code ${code}), restarting in 3s`);
      if (child.onExit) child.onExit();
      setTimeout(start, 3000);
    });
    if (child.onStart) child.onStart();
  };
  setImmediate(start);
  return child;
}

// ---------- UI Automation bridge: shuffle / repeat / favorite / seek / browsing ----------
let ui = null, uiSeq = 0;
const uiPending = new Map();

function uiRequest(obj, timeoutMs = 15000) {
  return new Promise((resolve, reject) => {
    if (!ui || !ui.proc) return reject(new Error('Apple Music controls are starting up'));
    const id = ++uiSeq;
    const timer = setTimeout(() => { uiPending.delete(id); reject(new Error('Apple Music took too long to respond')); }, timeoutMs);
    uiPending.set(id, { resolve, reject, timer });
    ui.send(JSON.stringify({ id, ...obj }));
  });
}

function onUiLine(line) {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.type === 'ext') {
    modeControl.onUi(msg, () => {
      uiFavorite = msg.favorite === undefined ? null : msg.favorite;
      if (!showPlayer()) return false;
      broadcast();
      return true;
    });
  } else if (msg.type === 'reply') {
    const p = uiPending.get(msg.id);
    if (!p) return;
    uiPending.delete(msg.id); clearTimeout(p.timer);
    if (msg.ok) p.resolve(msg.data); else p.reject(new Error(msg.error || 'failed'));
  }
}

// ---------- audio bridge: visualizer + Apple Music volume (edge-native.exe when it's there, else audio.ps1) ----------
// audioBridge (edge-helper/native.js) picks what runs it, starts it, and starts it again when it stops, as mediaBridge
// does for now playing. To the rest of this file it is a child like startChild's: proc, send and onStart.
function startAudio(onLine) {
  const child = {
    get proc() { return runner.child(); },
    send(line) { const proc = this.proc; if (proc && proc.stdin.writable) proc.stdin.write(line + '\n'); }
  };
  const runner = audioBridge({
    dir: DIR, native: config.native, bands: config.bars || 48, processMatch: PROCESS_MATCH, exists: fs.existsSync, log, stopping: () => stopping, spawn, setTimeout,
    started(proc) {
      readline.createInterface({ input: proc.stdout }).on('line', onLine);
      readline.createInterface({ input: proc.stderr }).on('line', line => { if (line.trim()) log('audio:', line.trim()); });
      if (child.onStart) child.onStart();
    }
  });
  setImmediate(() => runner.start());
  return child;
}

let audio = null, visOn = null, lastVis = '';
function audioSend(line) { if (audio) audio.send(line); }

let volTimer = null, volPending = null;
function setVolume(v) {
  if (!(v >= 0 && v <= 1)) return;
  state.volume = v; state.muted = false;
  volPending = v;
  if (volTimer) return;
  volTimer = setTimeout(() => { volTimer = null; audioSend(`vol ${volPending}`); }, 60);
}

function updateVis() {
  const want = [...wss.clients].some(c => c.readyState === 1 && c.wantsVis);
  if (want !== visOn) { visOn = want; audioSend(want ? 'vis on' : 'vis off'); }
}

function onAudioLine(line) {
  if (line.startsWith('V ')) {
    const bars = line.slice(2);
    if (bars === lastVis && /^0*$/.test(bars)) return;
    lastVis = bars;
    const data = JSON.stringify({ type: 'vis', b: bars });
    for (const c of wss.clients) if (c.readyState === 1 && c.wantsVis) c.send(data);
  } else if (line.startsWith('S ')) {
    const [v, m, found] = line.slice(2).split(' ');
    const next = { volume: Number(v), muted: m === '1', volumeAvailable: found === '1' };
    if (volTimer && next.volumeAvailable) next.volume = state.volume; // don't fight a drag in progress
    if (Object.keys(next).some(k => state[k] !== next[k])) { Object.assign(state, next); broadcast(); }
  }
}

// ---------- artwork for browse lists (Apple's public iTunes Search API, cached on disk) ----------
const crypto = require('crypto');
const ART_DIR = path.join(DIR, 'art-cache');
const ART_LOOKUP = config.artworkLookup !== false;
const artMem = new Map();      // key -> data URL | '' (none found)
const artQueue = [];           // { key, term, entity, waiters: Set<ws> }
let artBusy = false;

function artKeyFor(it) { return `${(it.artist || '').toLowerCase()}|${(it.album || it.title || '').toLowerCase()}`.slice(0, 200); }
function artFile(key) { return path.join(ART_DIR, crypto.createHash('sha1').update(key).digest('hex') + '.json'); }

function lookupArt(ws, items) {
  if (!ART_LOOKUP) return;
  // walk backwards so that, after unshift, the first item in the list is looked up first
  for (const it of items.slice(0, 60).reverse()) {
    if (!it || !(it.title || it.album)) continue;
    const key = artKeyFor(it);
    if (artMem.has(key)) { if (artMem.get(key)) reply(ws, { type: 'art', key, url: artMem.get(key) }); continue; }
    try {
      const cached = JSON.parse(fs.readFileSync(artFile(key), 'utf8'));
      artMem.set(key, cached.url || '');
      if (cached.url) reply(ws, { type: 'art', key, url: cached.url });
      continue;
    } catch { /* not cached yet */ }
    let q = artQueue.find(x => x.key === key);
    if (!q) {
      const term = it.album ? `${it.artist || ''} ${it.album}` : `${it.artist || ''} ${it.title}`;
      q = { key, term: term.trim(), entity: it.album ? 'album' : 'song', waiters: new Set() };
      artQueue.unshift(q); // newest requests first: they're what's on screen
    }
    q.waiters.add(ws);
  }
  if (artQueue.length > 200) artQueue.length = 200;
  pumpArt();
}

async function pumpArt() {
  if (artBusy || !artQueue.length) return;
  artBusy = true;
  const q = artQueue.shift();
  let url = '';
  try {
    const res = await fetch(`https://itunes.apple.com/search?media=music&limit=1&entity=${q.entity}&term=${encodeURIComponent(q.term)}`);
    if (res.status === 403 || res.status === 429) {
      artQueue.unshift(q);
      log('Artwork lookups rate-limited, pausing a minute');
      setTimeout(() => { artBusy = false; pumpArt(); }, 60000);
      return;
    }
    const j = await res.json();
    const src = j.results && j.results[0] && j.results[0].artworkUrl100;
    if (src) {
      const img = await fetch(src.replace('100x100bb', '120x120bb'));
      const buf = Buffer.from(await img.arrayBuffer());
      url = 'data:' + (img.headers.get('content-type') || 'image/jpeg') + ';base64,' + buf.toString('base64');
    }
    fs.mkdirSync(ART_DIR, { recursive: true });
    fs.writeFileSync(artFile(q.key), JSON.stringify({ url }));
  } catch (e) { log('Artwork lookup failed:', e.message); }
  artMem.set(q.key, url);
  if (url) for (const ws of q.waiters) reply(ws, { type: 'art', key: q.key, url });
  // Apple allows roughly 20 searches a minute
  setTimeout(() => { artBusy = false; pumpArt(); }, 3100);
}

// Cover for the current song when the player's own didn't come through.
async function findCover(trackKey, title, artist) {
  const missing = () => state.trackKey === trackKey && !state.art;
  if (!ART_LOOKUP || !title || !artist || !missing()) return;
  try {
    const res = await fetch(`https://itunes.apple.com/search?media=music&limit=5&entity=song&term=${encodeURIComponent(`${artist} ${title}`)}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const a = artist.toLowerCase();
    const hit = ((await res.json()).results || []).find(r => {
      const b = (r.artistName || '').toLowerCase();
      return r.artworkUrl100 && b && (a.includes(b) || b.includes(a)); // no cover beats someone else's
    });
    if (!hit) return log(`No cover found for ${title}`);
    const img = await fetch(hit.artworkUrl100.replace('100x100bb', '400x400bb'));
    if (!img.ok) throw new Error(`HTTP ${img.status}`);
    const url = `data:${img.headers.get('content-type') || 'image/jpeg'};base64,${Buffer.from(await img.arrayBuffer()).toString('base64')}`;
    if (!missing()) return;
    state.art = url;
    log(`Cover for ${title} came from the iTunes lookup`);
    broadcast();
  } catch (e) { log('Cover lookup failed:', e.message); }
}

let stopping = false;
function stopBridges() {
  stopping = true;
  rust.stop();
  for (const c of [bridge.child(), ui && ui.proc, audio && audio.proc]) if (c) { try { c.stdin.end(); c.kill(); } catch { /* ignore */ } }
}
function shutdown() { stopBridges(); process.exit(0); }
if (!HOSTED) {
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}
// The combined Edge helper calls this when it exits, so the bridges go with it.
module.exports = { stop: stopBridges };

startServers();
bridge.start();
ui = startChild('controls', 'uia.ps1', [], onUiLine);
ui.onExit = () => {
  for (const [, p] of uiPending) { clearTimeout(p.timer); p.reject(new Error('Apple Music controls restarted')); }
  uiPending.clear(); modeControl.uiGone();
  if (showPlayer()) broadcastNow();   // without Apple's window, apple-music-rust may be next
};
rust.start();
audio = startAudio(onAudioLine);
audio.onStart = () => { visOn = null; setTimeout(updateVis, 3000); };

// Leave a trace in helper.log if this process dies, so overnight stops can be diagnosed.
// (When loaded by the combined Edge helper, the host handles crashes and exit for everyone.)
if (!HOSTED) {
  process.on('uncaughtException', e => { log('Crashed:', (e && e.stack) || String(e)); process.exit(1); });
  process.on('unhandledRejection', e => log('Unhandled promise rejection:', (e && e.stack) || String(e)));
  process.on('exit', code => { try { log(`Helper exiting (code ${code})`); } catch { /* ignore */ } });
}
