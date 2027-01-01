// The Deck widget's back end: the button config (deck.json), running a pressed button's action,
// and which profile to show for the app in front (e.g. the WoW profile while WoW has focus).
// Keys are sent by the key sender, a process that stays running: edge-native.exe, or the PowerShell script
// deck-keys.ps1 without it (key-sender.js).
'use strict';
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const lights = require('./lights');
const battery = require('./battery');
const { keySender } = require('./key-sender');
const { parseJsonFile } = require('./json-file');

const DECK = process.env.DECK_FILE || path.join(__dirname, 'deck.json');
const EXAMPLE = path.join(__dirname, 'deck.example.json');
const ICON_DIRS = { edge: path.resolve(__dirname, '..', 'deck-edge', 'icons'), sd: path.join(__dirname, 'deck-icons'), wow: path.resolve(__dirname, '..', 'wow-streamdeck', 'png') };

// ---------- key names ----------
const VK = { ctrl: 0x11, control: 0x11, alt: 0x12, shift: 0x10, win: 0x5B,
  enter: 0x0D, return: 0x0D, esc: 0x1B, escape: 0x1B, tab: 0x09, space: 0x20, backspace: 0x08, delete: 0x2E, del: 0x2E, insert: 0x2D, ins: 0x2D,
  home: 0x24, end: 0x23, pageup: 0x21, pagedown: 0x22, left: 0x25, up: 0x26, right: 0x27, down: 0x28,
  capslock: 0x14, numlock: 0x90, scrolllock: 0x91, printscreen: 0x2C, pause: 0x13, menu: 0x5D,
  volumemute: 0xAD, volumedown: 0xAE, volumeup: 0xAF, medianext: 0xB0, mediaprevious: 0xB1, mediaprev: 0xB1, mediastop: 0xB2, mediaplaypause: 0xB3,
  ';': 0xBA, '=': 0xBB, plus: 0xBB, ',': 0xBC, comma: 0xBC, '-': 0xBD, minus: 0xBD, '.': 0xBE, period: 0xBE, '/': 0xBF, '`': 0xC0, '[': 0xDB, '\\': 0xDC, ']': 0xDD, "'": 0xDE,
  numpadmultiply: 0x6A, numpadadd: 0x6B, numpadsubtract: 0x6D, numpaddecimal: 0x6E, numpaddivide: 0x6F };
for (let i = 0; i < 26; i++) VK[String.fromCharCode(97 + i)] = 0x41 + i;
for (let i = 0; i < 10; i++) { VK[String(i)] = 0x30 + i; VK['numpad' + i] = 0x60 + i; }
for (let i = 1; i <= 24; i++) VK['f' + i] = 0x6F + i;
const MODS = [0x11, 0x12, 0x10, 0x5B];

// Display names for the editor and the Stream Deck import, e.g. 0x70 -> "F1".
const NAMES = {};
for (const [k, v] of Object.entries(VK)) if (!(v in NAMES)) NAMES[v] = k.length === 1 ? k.toUpperCase() : k.replace(/^./, c => c.toUpperCase()).replace(/^F(\d+)$/, 'F$1');
Object.assign(NAMES, { 0x11: 'Ctrl', 0x12: 'Alt', 0x10: 'Shift', 0x5B: 'Win', 0x70: 'F1', 0xAD: 'VolumeMute', 0xAE: 'VolumeDown', 0xAF: 'VolumeUp',
  0xB0: 'MediaNext', 0xB1: 'MediaPrevious', 0xB3: 'MediaPlayPause', 0x21: 'PageUp', 0x22: 'PageDown', 0xBC: 'Comma', 0xBE: 'Period', 0xBB: 'Plus', 0xBD: 'Minus' });
for (let i = 1; i <= 24; i++) NAMES[0x6F + i] = 'F' + i;

// "Ctrl+Alt+Shift+F1" -> [0x11, 0x12, 0x10, 0x70], modifiers first.
function parseKeys(s) {
  const parts = String(s || '').split('+').map(p => p.trim().toLowerCase()).filter(Boolean);
  if (!parts.length) throw new Error('no keys');
  const vks = parts.map(p => { if (!(p in VK)) throw new Error(`unknown key "${p}"`); return VK[p]; });
  return [...vks.filter(v => MODS.includes(v)), ...vks.filter(v => !MODS.includes(v))];
}
const keysName = vks => vks.map(v => NAMES[v] || `0x${v.toString(16)}`).join('+');

// ---------- config ----------
function load() {
  for (const f of [DECK, EXAMPLE]) { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { /* next */ } }
  return { grid: { cols: 5, rows: 4 }, profiles: [{ id: 'default', name: 'Default', apps: [], pages: [{ id: 'main', name: 'Main', buttons: {} }] }] };
}
function save(cfg) {
  if (!cfg || !Array.isArray(cfg.profiles) || !cfg.profiles.length) throw new Error('needs at least one profile');
  fs.writeFileSync(DECK, JSON.stringify(cfg, null, 2) + '\n');
  setTimeout(updateWatch, 0);
}
function findButton(cfg, profile, page, pos) {
  const pr = cfg.profiles.find(p => p.id === profile);
  const pg = pr && pr.pages.find(p => p.id === page);
  return pg && pg.buttons && pg.buttons[pos];
}

// ---------- the key sender ----------
let sender = null, log = () => {};
const state = { fg: '', fullscreen: false, profile: null, volume: null, appVol: {} };
const listeners = new Set(), volListeners = new Set();
// Windows UI that shouldn't switch the deck away from the app you were in: Alt+Tab, Task View, the taskbar, Start.
const SHELL_CLASSES = /^(ForegroundStaging|MultitaskingViewFrame|XamlExplorerHostIslandWindow|TaskSwitcherWnd|Shell_TrayWnd|Shell_SecondaryTrayWnd|Windows\.UI\.Core\.CoreWindow|NotifyIconOverflowWindow|TopLevelWindowForOverflowXamlIsland)$/;

function profileFor(fg) {
  const cfg = load();
  const name = String(fg || '').toLowerCase();
  const hit = cfg.profiles.find(p => (p.apps || []).some(a => a.toLowerCase().replace(/\.exe$/, '') === name));
  return (hit || cfg.profiles[0]).id;
}

// What the key sender reports, a line at a time.
function heard(line) {
  if (line.startsWith('fg ')) {
    const [, proc, full, cls = ''] = /^fg (\S+) ([01]) ?(.*)$/.exec(line) || [];
    if (!proc || SHELL_CLASSES.test(cls)) return;
    state.fg = proc; state.fullscreen = full === '1';
    const prof = profileFor(proc);
    if (prof !== state.profile) { state.profile = prof; for (const fn of listeners) fn({ profile: prof, fg: proc }); }
    updateWatch();
  } else if (line.startsWith('vol ')) {
    const [, lvl, muted] = line.split(' ');
    state.volume = lvl === '-' ? null : { level: Number(lvl), muted: muted === '1' };
    emitVolume();
  } else if (line.startsWith('avol ')) {
    const [, proc, lvl, muted] = line.split(' ');
    state.appVol[proc.toLowerCase()] = lvl === '-' ? null : { level: Number(lvl), muted: muted === '1' };
    emitVolume();
  } else if (line.startsWith('bats')) {
    battery.ingest(line);
  }
}

// "native": false in prefs.json (next to this file) keeps edge-native.exe out of it: deck-keys.ps1 then sends the
// keys, as it did before there was an exe. Read once, when the dashboard starts. The dashboard keeps its own
// choices in that file and leaves what it doesn't know alone, so a line added by hand stays.
function nativePref(file) {
  if (!fs.existsSync(file)) return undefined;
  try { return parseJsonFile(file).native; }
  catch (e) { log(`Deck key sender: prefs.json can't be read, so "native" in it counts for nothing: ${e.message}`); return undefined; }
}

// What the key sender touches the PC with, and where prefs.json is. Only a test hands in its own (test/deck.test.js),
// so that nothing there starts a process or reads the dashboard's own files.
const PC = { spawn, setTimeout, exists: fs.existsSync, prefs: path.join(__dirname, 'prefs.json') };

// Made at the first use, and once.
function keys(pc = PC) {
  if (!sender) sender = keySender({
    dir: __dirname, native: nativePref(pc.prefs), exists: pc.exists, log: (...a) => log(...a), spawn: pc.spawn, setTimeout: pc.setTimeout,
    started: () => { lastWatch = null; pc.setTimeout(updateWatch, 500); },   // a new key sender watches nothing yet
    line: heard
  });
  return sender;
}
const command = line => keys().command(line);

// Runs a configured button. Only actions saved in deck.json can run, never keys sent by the caller.
// value: only for a slider (a number 0-100, or 'mute' for a tap on its icon).
async function press(profile, page, pos, value) {
  const b = findButton(load(), profile, page, pos);
  if (!b || !b.action) throw new Error('no such button');
  const a = b.action;
  if (a.type === 'volume') {
    const proc = a.app === 'front' ? state.fg : a.app;
    if (a.app && !/^[\w.\- ]+$/.test(proc || '')) throw new Error('no app in front');
    if (value === 'mute') return command(proc ? 'AM ' + proc : 'M');
    return setVolume(Number(value), proc);
  }
  if (a.type === 'hue-dim' || a.type === 'keylight-dim') return lights.setLevel(a, value === 'toggle' ? 'toggle' : Number(value));
  if (lights.isLight(a.type)) return lights.run(a);
  switch (a.type) {
    case 'keys': return command('K ' + parseKeys(a.keys).join(','));
    case 'text':
      await command('T ' + Buffer.from(String(a.text || ''), 'utf8').toString('base64'));
      if (a.enter) await command('K ' + VK.enter);
      return;
    case 'open':
      // Same as Stream Deck's Open: a command line, started detached in its own window.
      // /s with the whole line in quotes: cmd strips just those outer quotes and keeps the ones inside.
      spawn('cmd.exe', ['/d', '/s', '/c', `"start "" ${a.command}"`], { detached: true, stdio: 'ignore', windowsVerbatimArguments: true }).unref();
      return;
    case 'screens-off': return command('S');
    case 'battery': return battery.refresh();   // a tap reads it again now
    case 'webhook': return webhook(a);
    case 'app':
      // Start menu apps, through the App Launcher helper: starts each one, or brings it to the
      // front if it's already open (so OBS never shows "already running"). No console window.
      return launchApps(Array.isArray(a.apps) ? a.apps : []);
    case 'shadowplay':
      // NVIDIA's overlay hotkey for this action, as set in the NVIDIA App
      return command('K ' + (await require('./shadowplay').keysFor(a.op)).join(','));
    case 'edge-sleep':
      // The Edge helper's sleep cover, called directly: no global hotkey, so nothing clashes with game binds.
      return new Promise((resolve, reject) => {
        const op = ['sleep', 'wake'].includes(a.op) ? (a.op === 'sleep' ? '/sleep' : '/wake') : '/sleep/toggle';
        require('http').get({ host: '127.0.0.1', port: 6792, path: op, timeout: 2000 }, r => { r.resume(); r.statusCode < 400 ? resolve() : reject(new Error(`helper said ${r.statusCode}`)); })
          .on('timeout', function () { this.destroy(new Error('Edge helper not answering')); })
          .on('error', e => reject(new Error('Edge helper not running: ' + e.message)));
      });
    default: throw new Error(`"${a.type}" isn't something the server runs`);
  }
}

// While dragging, the slider sends many values; only the newest one waiting gets sent.
// proc: an app's process name for its own volume, or none for the system volume.
const volNext = {}, volBusy = {};
function setVolume(v, proc) {
  if (!Number.isFinite(v)) return Promise.reject(new Error('bad volume'));
  const k = proc || '';
  volNext[k] = Math.round(Math.max(0, Math.min(100, v)));
  if (volBusy[k]) return Promise.resolve();
  volBusy[k] = true;
  const loop = () => {
    if (volNext[k] === undefined) { volBusy[k] = false; return Promise.resolve(); }
    const n = volNext[k]; delete volNext[k];
    return command(proc ? `AV ${n} ${proc}` : 'V ' + n).catch(e => log('Deck volume: ' + e.message)).then(loop);
  };
  return loop();
}
// Tells the key sender which apps' volumes to report: the ones on app sliders, plus the app in front
// when a slider follows it.
let lastWatch = null;
function updateWatch() {
  const apps = new Set();
  for (const pr of load().profiles) for (const pg of pr.pages) for (const b of Object.values(pg.buttons || {})) {
    const a = b && b.action;
    if (a && a.type === 'volume' && a.app) apps.add(a.app === 'front' ? state.fg : a.app);
  }
  const list = [...apps].filter(x => x && /^[\w.\- ]+$/.test(x)).join(',');
  if (list === lastWatch) return;
  lastWatch = list;
  command('W ' + list).catch(() => {});
}

// Calls a URL saved on the button (an n8n or Home Assistant webhook, say). The button flashes red
// if it doesn't answer with a 2xx within 15 s.
async function webhook(a) {
  let url;
  try { url = new URL(String(a.url || '')); } catch { throw new Error('no valid URL'); }
  if (!/^https?:$/.test(url.protocol)) throw new Error('only http(s) URLs');
  const method = a.method === 'GET' ? 'GET' : 'POST';
  const body = method === 'POST' && a.body ? String(a.body) : undefined;
  let json = false; if (body) try { JSON.parse(body); json = true; } catch { /* plain text */ }
  const r = await fetch(url, { method, body, signal: AbortSignal.timeout(15000),
    headers: body ? { 'content-type': json ? 'application/json' : 'text/plain' } : {} });
  if (!r.ok) throw new Error(`webhook answered ${r.status}`);
  log(`Deck webhook: ${method} ${url.host} -> ${r.status}`);
}

function launchApps(ids) {
  ids = ids.filter(x => typeof x === 'string' && x).slice(0, 8);
  if (!ids.length) return Promise.reject(new Error('no app picked'));
  return new Promise((resolve, reject) => {
    const ws = new WebSocket('ws://127.0.0.1:6794');
    const t = setTimeout(() => { ws.close(); reject(new Error('App launcher helper not answering')); }, 3000);
    ws.onopen = () => {
      for (const id of ids) ws.send(JSON.stringify({ action: 'launch', id }));
      clearTimeout(t); setTimeout(() => { ws.close(); resolve(); }, 300);
    };
    ws.onerror = () => { clearTimeout(t); reject(new Error('Edge helper (App launcher) not running')); };
  });
}

function icon(rel) {
  const m = /^(\w+)\/(.+)$/.exec(String(rel || ''));
  const base = m && ICON_DIRS[m[1]];
  if (!base) return null;
  const p = path.normalize(path.join(base, m[2]));
  return p.startsWith(base + path.sep) ? p : null;
}
function iconList() {
  const out = [];
  for (const [prefix, dir] of Object.entries(ICON_DIRS)) {
    try { for (const f of fs.readdirSync(dir)) if (/\.(png|svg|jpg)$/i.test(f)) out.push(`${prefix}/${f}`); } catch { /* missing */ }
  }
  return out;
}

// The key sender's part of init. `pc` is for a test: see PC.
function startKeys(opts = {}) {
  if (opts.log) log = opts.log;
  keys(opts.pc).start();
  battery.setAsk(() => command('B'));
}
function init(opts = {}) {
  startKeys({ log: opts.log });
  lights.init({ log });
}
const onChange = fn => listeners.add(fn);
const volSnapshot = () => ({ system: state.volume, apps: state.appVol, fg: state.fg });
function emitVolume() { const v = volSnapshot(); for (const fn of volListeners) fn(v); }
const current = () => ({ profile: state.profile || profileFor(state.fg), fg: state.fg, volume: volSnapshot() });
const onVolume = fn => volListeners.add(fn);
const foreground = () => ({ app: state.fg, fullscreen: state.fullscreen });

module.exports = { init, startKeys, load, save, press, parseKeys, keysName, icon, iconList, onChange, onVolume, current, foreground, VK, ICON_DIRS, lights, battery };
