// Makes the README screenshots: the real widget pages from this repo, drawn by headless Microsoft Edge
// with the made-up data in samples.js. No widget, helper or dashboard file is changed, and the pages
// fetch nothing from the internet. README.md in this folder says how it works.
//   node docs/screenshots/make.js              every picture
//   node docs/screenshots/make.js discord deck  only those
// Needs Node 22 or newer and Microsoft Edge (or set EDGE_EXE to a Chromium browser).
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const http = require('http');
const { spawn, spawnSync } = require('child_process');
const S = require('./samples');

const ROOT = path.resolve(__dirname, '..', '..');
const DASHBOARD = path.join(ROOT, 'edge-dashboard');
// The dashboard and the helpers use 6789-6812. These are 20000 higher, so a running dashboard is left alone.
const DASH_PORT = 26800, DEBUG_PORT = 26900;
const DASH = `http://127.0.0.1:${DASH_PORT}`;
const SETTLE_MS = 4000;   // after the page has loaded: time for the data to arrive and the bars to finish moving

// The pictures. Sizes are the Edge's own slots: S 840x344, M 840x704, Wide 1690x344, the whole screen 2560x720.
// Each widget is drawn at the size it is normally given on the Edge: most of them lay themselves out differently at another.
const SHOTS = [
  { name: 'dashboard', page: 'Main', w: 2560, h: 720 },   // the dashboard's own page, with layout.example.json's "Main" page
  { name: 'discord', w: 840, h: 704 },
  { name: 'apple-music', w: 840, h: 344 },
  { name: 'notifications', w: 1690, h: 344 },
  { name: 'sensor-box', w: 840, h: 344 },
  { name: 'teams', w: 840, h: 704 },
  // The launcher's app slots are filled in by its build.js from this PC's Start menu, so the picture uses
  // the source page and its own ?apps= preview switch.
  { name: 'launcher', w: 840, h: 344, query: '?apps=' + encodeURIComponent(S.launcher.ids.join('|')) },
  { name: 'weather', w: 840, h: 344 },
  { name: 'claude', w: 840, h: 704 },
  { name: 'homelab', w: 840, h: 344 },
  { name: 'timer', w: 840, h: 344 },
  { name: 'garmin', w: 840, h: 344 },
  { name: 'deck', w: 840, h: 704 },
];

// ---------- the widgets, from the dashboard's own list ----------
const widgets = Object.entries(JSON.parse(fs.readFileSync(path.join(DASHBOARD, 'widgets.json'), 'utf8')).widgets)
  .map(([id, w]) => ({ id, port: w.port + 20000, dir: id === 'launcher' ? 'launcher-edge/widget-src' : w.dir }));
const ourPorts = new Set([DASH_PORT, ...widgets.map(w => w.port)]);

// What settings.json would hold: the two widgets that show nothing until they are set up.
const SETTINGS = { weather: { weatherPlace: S.weather.place }, garmin: { garminApi: DASH + '/garmin' } };
// What stand-ins.js hands each widget: its helper's WebSocket by port, and what it would have saved itself.
const STAND_INS = {
  discord: { ws: { 6789: S.discord } },
  'apple-music': { ws: { 6790: S.music } },
  notifications: { ws: { 6791: S.notifications } },
  teams: { ws: { 6793: S.teams } },
  launcher: { ws: { 6794: { apps: S.launcher.apps } } },
  timer: { storage: { timer: JSON.stringify(S.timer) } },
};

// ---------- serving the widgets the way edge-dashboard/server.js does ----------
const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json',
  '.png': 'image/png', '.jpg': 'image/jpeg', '.svg': 'image/svg+xml', '.ico': 'image/x-icon', '.woff2': 'font/woff2', '.ttf': 'font/ttf' };
const HEADERS = { 'cache-control': 'no-store', 'access-control-allow-origin': '*' };
const SHIM = fs.readFileSync(path.join(DASHBOARD, 'shim.js'), 'utf8');
const STAND_INS_JS = fs.readFileSync(path.join(__dirname, 'stand-ins.js'), 'utf8');
const inline = obj => JSON.stringify(obj).replace(/</g, '\\u003c');

// server.js puts the saved settings and shim.js at the end of <head>. The same here, plus stand-ins.js
// at the start of <head>, before anything of the widget's runs.
function inject(html, id) {
  const shot = inline({ now: S.NOW, ...STAND_INS[id] }).replaceAll('{{dash}}', DASH);
  const first = `<script>${STAND_INS_JS.replace('__SHOT__', () => shot)}</script>`;
  const last = `<script>window.__edgeSettings=${inline(SETTINGS[id] || {})};window.__edgeApi='${DASH}';</script><script>${SHIM}</script>`;
  html = html.replace(/<head[^>]*>/i, m => m + first);
  return /<\/head>/i.test(html) ? html.replace(/<\/head>/i, () => last + '</head>') : last + html;
}

function sendFile(res, file, transform) {
  fs.readFile(file, (err, data) => {
    if (err) { res.writeHead(404, HEADERS); return res.end(); }
    if (transform) data = transform(data.toString('utf8'));
    res.writeHead(200, { 'content-type': TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream', ...HEADERS });
    res.end(data);
  });
}
function safeJoin(base, urlPath) {
  const p = path.normalize(path.join(base, decodeURIComponent(urlPath.split('?')[0])));
  return p === base || p.startsWith(base + path.sep) ? p : null;
}
function widgetHandler(w) {
  const base = path.resolve(ROOT, w.dir);
  return (req, res) => {
    let p = req.url.split('?')[0];
    if (p === '/') p = '/index.html';
    const file = safeJoin(base, p);
    if (!file) { res.writeHead(403); return res.end(); }
    sendFile(res, file, p === '/index.html' ? html => inject(html, w.id) : null);
  };
}

// ---------- the dashboard's page and API, and the sample answers ----------
const json = (res, obj) => { res.writeHead(200, { 'content-type': 'application/json', ...HEADERS }); res.end(JSON.stringify(obj)); };
// A server-sent event stream that stays open, like the helpers' /events.
const stream = (res, first) => { res.writeHead(200, { 'content-type': 'text/event-stream', ...HEADERS }); res.write(first); };

let dashPage = 'Main';
// layout.example.json with one of its pages, and the widgets on the ports used here.
function layout() {
  const example = JSON.parse(fs.readFileSync(path.join(DASHBOARD, 'layout.example.json'), 'utf8'));
  return { ...example, pages: example.pages.filter(p => p.name === dashPage), widgets: Object.fromEntries(widgets.map(w => [w.id, { dir: w.dir, port: w.port }])) };
}
// The sample Deck, with the WoW profile from deck.example.json as its second profile.
function deckConfig() {
  const example = JSON.parse(fs.readFileSync(path.join(DASHBOARD, 'deck.example.json'), 'utf8'));
  return { ...S.deck.config, profiles: [...S.deck.config.profiles, ...example.profiles.filter(p => p.id === 'wow')] };
}
// Deck button images, from the same folders deck.js reads ("edge/..." and "wow/...").
const ICON_DIRS = { edge: path.join(ROOT, 'deck-edge', 'icons'), wow: path.join(ROOT, 'wow-streamdeck', 'png') };

function dashHandler(req, res) {
  const p = req.url.split('?')[0];
  if (req.method !== 'GET') { res.writeHead(204, HEADERS); return res.end(); }
  // edge-dashboard/server.js
  if (p === '/' || p === '/index.html') return sendFile(res, path.join(DASHBOARD, 'dashboard.html'));
  if (p === '/layout.json') return json(res, layout());
  if (p === '/api/events') return stream(res, ': hi\n\n');
  if (p === '/api/sensors') return json(res, S.sensors);
  if (p === '/api/fps') return json(res, S.fps);
  if (p === '/api/deck') return json(res, { config: deckConfig(), profile: S.deck.profile, fg: S.deck.fg, volume: S.deck.volume, lights: S.deck.lights });
  if (p.startsWith('/deck-icon/')) {
    const m = /^(\w+)\/(.+)$/.exec(decodeURIComponent(p.slice('/deck-icon/'.length)));
    const file = m && ICON_DIRS[m[1]] && safeJoin(ICON_DIRS[m[1]], m[2]);
    if (!file) { res.writeHead(404, HEADERS); return res.end(); }
    return sendFile(res, file);
  }
  // the fitness-sync database (PostgREST) the Garmin widget reads
  if (p === '/garmin/garmin_daily') return json(res, S.garmin);
  // what the helpers and Open-Meteo would answer; see reroute()
  if (p === '/sample/system') return json(res, S.system);
  if (p === '/sample/claude/events') return stream(res, `retry: 3000\ndata: ${JSON.stringify(S.claude)}\n\n`);
  if (p === '/sample/homelab/events') return stream(res, `retry: 3000\ndata: ${JSON.stringify(S.homelab)}\n\n`);
  if (p === '/sample/weather/geocode') return json(res, S.weather.geocode);
  if (p === '/sample/weather/forecast') return json(res, S.weather.forecast);
  const icon = /^\/sample\/launcher\/icon\/([0-9a-f]+)\.png$/.exec(p);
  if (icon && S.launcher.icons[icon[1]]) { res.writeHead(200, { 'content-type': 'image/svg+xml', ...HEADERS }); return res.end(S.launcher.icons[icon[1]]); }
  res.writeHead(404, HEADERS); res.end();   // also /missing-avatar.png: a Discord picture that doesn't load
}

// Addresses the widgets have built in. The browser is told to fetch the sample answer instead, so no
// helper has to run and no page reaches the internet. Anything not listed here is refused.
function reroute(url) {
  let u; try { u = new URL(url); } catch { return null; }
  if (u.protocol === 'data:' || u.protocol === 'about:' || u.protocol === 'blob:') return url;
  if (u.hostname === '127.0.0.1' && ourPorts.has(Number(u.port))) return url;
  if (u.host === 'localhost:6792' && u.pathname === '/') return DASH + '/sample/system';                      // Sensor Box memory (edge-helper/system.js)
  if (u.host === 'localhost:6794' && u.pathname.startsWith('/icon/')) return DASH + '/sample/launcher' + u.pathname;   // App Launcher icons
  if (u.host === 'localhost:6795' && u.pathname === '/events') return DASH + '/sample/claude/events';
  if (u.host === 'localhost:6796' && u.pathname === '/events') return DASH + '/sample/homelab/events';
  if (u.host === 'geocoding-api.open-meteo.com') return DASH + '/sample/weather/geocode';
  if (u.host === 'api.open-meteo.com') return DASH + '/sample/weather/forecast';
  return null;
}

function listen(port, handler) {
  return new Promise((resolve, reject) => {
    const s = http.createServer(handler);
    s.once('error', reject);
    s.listen(port, '127.0.0.1', () => resolve(s));
  });
}

// ---------- the browser, driven over its DevTools connection ----------
function findEdge() {
  const places = [process.env.EDGE_EXE, 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe', 'C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe'];
  const exe = places.find(p => p && fs.existsSync(p));
  if (!exe) throw new Error('Microsoft Edge not found. Set EDGE_EXE to msedge.exe or chrome.exe.');
  return exe;
}
const sleep = ms => new Promise(r => setTimeout(r, ms));
const getJson = url => new Promise((resolve, reject) => http.get(url, r => { let b = ''; r.on('data', c => { b += c; }); r.on('end', () => { try { resolve(JSON.parse(b)); } catch (e) { reject(e); } }); }).on('error', reject));

async function connect() {
  let version = null;
  for (let i = 0; i < 100 && !version; i++) { try { version = await getJson(`http://127.0.0.1:${DEBUG_PORT}/json/version`); } catch { await sleep(200); } }
  if (!version) throw new Error('The browser did not start its DevTools port.');
  const ws = new WebSocket(version.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = () => reject(new Error('Could not connect to the browser.')); });
  let nextId = 0;
  const pending = new Map(), listeners = [];
  ws.onmessage = ev => {
    const m = JSON.parse(ev.data);
    if (m.id) { const p = pending.get(m.id); pending.delete(m.id); if (p) (m.error ? p.reject(new Error(m.error.message)) : p.resolve(m.result)); return; }
    for (const l of listeners) if (l.session === m.sessionId && l.method === m.method) l.fn(m.params);
  };
  return {
    version: version.Browser,
    send: (method, params = {}, sessionId) => new Promise((resolve, reject) => { const id = ++nextId; pending.set(id, { resolve, reject }); ws.send(JSON.stringify({ id, method, params, sessionId })); }),
    on: (session, method, fn) => listeners.push({ session, method, fn }),
    close: () => ws.close(),
  };
}

async function shoot(cdp, shot) {
  const url = shot.page ? DASH + '/' : `http://127.0.0.1:${widgets.find(w => w.id === shot.name).port}/${shot.query || ''}`;
  if (shot.page) dashPage = shot.page;
  const { targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  const send = (method, params) => cdp.send(method, params, sessionId);
  const problems = [];
  await send('Emulation.setDeviceMetricsOverride', { width: shot.w, height: shot.h, deviceScaleFactor: 1, mobile: false });
  cdp.on(sessionId, 'Fetch.requestPaused', ({ requestId, request }) => {
    const to = reroute(request.url);
    if (!to) { problems.push('refused ' + request.url); return send('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }).catch(() => {}); }
    send('Fetch.continueRequest', to === request.url ? { requestId } : { requestId, url: to }).catch(() => {});
  });
  cdp.on(sessionId, 'Runtime.exceptionThrown', ({ exceptionDetails: d }) => problems.push('script error: ' + ((d.exception && d.exception.description) || d.text)));
  await send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  await send('Runtime.enable');
  await send('Page.enable');
  const loaded = new Promise(resolve => cdp.on(sessionId, 'Page.loadEventFired', resolve));
  await send('Page.navigate', { url });
  await Promise.race([loaded, sleep(15000)]);
  await sleep(SETTLE_MS);
  const { data } = await send('Page.captureScreenshot', { format: 'png' });
  await cdp.send('Target.closeTarget', { targetId });
  const file = path.join(__dirname, shot.name + '.png');
  fs.writeFileSync(file, Buffer.from(data, 'base64'));
  console.log(`${(shot.name + '.png').padEnd(20)} ${shot.w}x${shot.h}  ${fs.statSync(file).size} bytes`);
  for (const p of problems) console.log('  ! ' + p);
  return problems.length;
}

async function main() {
  const only = process.argv.slice(2);
  const shots = only.length ? SHOTS.filter(s => only.includes(s.name)) : SHOTS;
  if (!shots.length) throw new Error(`No such picture. There are: ${SHOTS.map(s => s.name).join(', ')}`);

  const servers = [await listen(DASH_PORT, dashHandler)];
  for (const w of widgets) servers.push(await listen(w.port, widgetHandler(w)));

  // A throwaway browser profile, removed afterwards. EDGE_SHOTS_TMP picks where it goes.
  const profile = fs.mkdtempSync(path.join(process.env.EDGE_SHOTS_TMP || os.tmpdir(), 'edge-shots-'));
  const browser = spawn(findEdge(), ['--headless=new', '--disable-gpu', '--no-first-run', '--no-default-browser-check', '--hide-scrollbars', '--mute-audio',
    '--disable-background-networking', '--disable-component-update', '--disable-sync', '--force-device-scale-factor=1',
    `--remote-debugging-port=${DEBUG_PORT}`, `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
  let exited = false;
  browser.on('exit', () => { exited = true; });
  let problems = 0;
  try {
    const cdp = await connect();
    console.log(`${cdp.version}, sample time ${new Date(S.NOW).toString()}`);
    for (const shot of shots) problems += await shoot(cdp, shot);
    await cdp.send('Browser.close').catch(() => {});
    cdp.close();
  } finally {
    for (let i = 0; i < 25 && !exited; i++) await sleep(200);
    // Still there: stop the browser this script started (and the processes it started), nothing else.
    if (!exited && process.platform === 'win32') spawnSync('taskkill', ['/PID', String(browser.pid), '/T', '/F'], { stdio: 'ignore' });
    else if (!exited) browser.kill();
    for (const s of servers) { s.closeAllConnections(); s.close(); }
    for (let i = 0; i < 10; i++) { try { fs.rmSync(profile, { recursive: true, force: true }); break; } catch { await sleep(300); } }
  }
  if (problems) { console.log(`${problems} problem(s) above: check those pictures.`); process.exitCode = 1; }
}

main().catch(e => { console.error(e.message); process.exit(1); });
