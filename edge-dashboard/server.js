// Local web server for the Edge dashboard.
//   127.0.0.1:6800        the dashboard page and layout.json
//   127.0.0.1:<port>      one port per widget (from layout.json), so each widget has its own
//                         origin and storage, just like separate widgets in iCUE.
// index.html gets the saved settings and shim.js injected at the end of <head>.
// Run on its own for a browser preview: node server.js
'use strict';
const http = require('http');
const fs = require('fs');
const path = require('path');
const { EventEmitter } = require('events');
const sensors = require('./sensors');
const deck = require('./deck');
const fps = require('./fps');
const muteLights = require('./mute-lights');

const ROOT = path.resolve(__dirname, '..');
const DASH_PORT = 6800;
// widgets.json (in git): every widget's folder and port. layout.json (yours, git-ignored): your pages and
// screen settings; made from layout.example.json the first time. loadLayout() puts the two together.
const LAYOUT = path.join(__dirname, 'layout.json');
const LAYOUT_EXAMPLE = path.join(__dirname, 'layout.example.json');
const WIDGETS = path.join(__dirname, 'widgets.json');
const SETTINGS = path.join(__dirname, 'settings.json');
const TYPES = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json',
  '.png': 'image/png', '.jpg': 'image/jpeg', '.svg': 'image/svg+xml', '.ico': 'image/x-icon', '.woff2': 'font/woff2', '.ttf': 'font/ttf' };

const readJson = (f, fallback) => { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { return fallback; } };
// Your layout (or the example), with the widgets from widgets.json. A widget only listed in an older
// layout.json still counts; widgets.json wins for the ones in both.
function loadLayout() {
  const mine = readJson(LAYOUT, null) || readJson(LAYOUT_EXAMPLE, { pages: [] });
  const asMap = w => Array.isArray(w) ? Object.fromEntries(w.map(x => [x.id, x])) : (w || {});
  return { ...mine, widgets: { ...asMap(mine.widgets), ...asMap(readJson(WIDGETS, {}).widgets) } };
}
// First run: start your layout.json from the example, so the layout editor has a file to save into.
function ensureLayout() {
  if (!fs.existsSync(LAYOUT) && fs.existsSync(LAYOUT_EXAMPLE)) fs.copyFileSync(LAYOUT_EXAMPLE, LAYOUT);
}
// layout.json "widgets" is { id: { dir, port } }; this returns [{ id, dir, port }].
const widgetList = layout => Array.isArray(layout.widgets) ? layout.widgets : Object.entries(layout.widgets || {}).map(([id, w]) => ({ id, ...w }));
const loadSettings = () => readJson(SETTINGS, {});

function sendFile(res, file, transform) {
  fs.readFile(file, (err, data) => {
    if (err) { res.writeHead(404); return res.end(); }
    const type = TYPES[path.extname(file).toLowerCase()] || 'application/octet-stream';
    if (transform) data = transform(data.toString('utf8'));
    res.writeHead(200, { 'content-type': type, 'cache-control': 'no-store' });
    res.end(data);
  });
}

function safeJoin(base, urlPath) {
  const p = path.normalize(path.join(base, decodeURIComponent(urlPath.split('?')[0])));
  return p === base || p.startsWith(base + path.sep) ? p : null;
}

const SHIM = fs.readFileSync(path.join(__dirname, 'shim.js'), 'utf8');
function inject(html, widgetId) {
  const settings = JSON.stringify(loadSettings()[widgetId] || {}).replace(/</g, '\\u003c');
  const tag = `<script>window.__edgeSettings=${settings};window.__edgeApi='http://127.0.0.1:${DASH_PORT}';</script><script>${SHIM}</script>`;
  return /<\/head>/i.test(html) ? html.replace(/<\/head>/i, tag + '</head>') : tag + html;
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

// ---------- widget properties, read from each widget's <meta name="x-icue-property"> tags ----------
const decodeEntities = s => s.replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
const PLUGINS_STUB = { Sensorsdataprovider: { getDefaultSensorIdBlock: (type, hint) => `auto:${type}:${hint}` } };
function evalExpr(expr) {
  if (expr == null || expr === '') return undefined;
  try { return new Function('tr', 'plugins', 'return (' + expr + ');')(s => s, PLUGINS_STUB); } catch { return expr; }
}
function readProps(w) {
  const html = fs.readFileSync(path.join(ROOT, w.dir, 'index.html'), 'utf8');
  const props = [];
  for (const tag of html.match(/<meta\s+name="x-icue-property"[^>]*>/g) || []) {
    const attrs = {};
    for (const [, k, v] of tag.matchAll(/([\w-]+)="([^"]*)"/g)) attrs[k] = decodeEntities(v);
    if (!attrs.content) continue;
    props.push({
      key: attrs.content, type: attrs['data-type'] || 'textfield', label: evalExpr(attrs['data-label']) || attrs.content,
      default: evalExpr(attrs['data-default']), values: evalExpr(attrs['data-values']),
      min: attrs['data-min'] != null ? Number(attrs['data-min']) : undefined, max: attrs['data-max'] != null ? Number(attrs['data-max']) : undefined,
      step: attrs['data-step'] != null ? Number(attrs['data-step']) : undefined, unit: evalExpr(attrs['data-unit-label']),
    });
  }
  let groups = [];
  const g = /<script[^>]*id="x-icue-groups"[^>]*>([\s\S]*?)<\/script>/.exec(html);
  if (g) { try { groups = JSON.parse(g[1]).map(x => ({ title: evalExpr(x.title) || x.title, properties: x.properties || [] })); } catch { /* ignore */ } }
  let name = w.id;
  try { name = JSON.parse(fs.readFileSync(path.join(ROOT, w.dir, 'manifest.json'), 'utf8')).name || w.id; } catch { /* ignore */ }
  return { id: w.id, name, port: w.port, props, groups };
}

// ---------- live updates (Server-Sent Events) ----------
const events = new EventEmitter();
const clients = new Set();
// What Deck buttons show live: lights, OBS, the jiggler, and mouse / keyboard batteries.
const liveState = () => ({ ...deck.lights.stateNow(), ...deck.battery.state() });

function broadcast(event, data) {
  const msg = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
  for (const res of clients) res.write(msg);
}

// layout.json / widgets.json, written the way they're laid out by hand: one line per widget and per slot.
// Each part is only written when it's there, so the same function writes either file.
function layoutText(layout) {
  const { widgets, pages, ...rest } = layout;
  const pad = (s, n) => s + ' '.repeat(Math.max(1, n - s.length));
  const parts = [];
  const top = Object.entries(rest).map(([k, v]) => `  ${JSON.stringify(k)}: ${JSON.stringify(v).replace(/,"/g, ', "').replace(/":/g, '": ').replace(/^\{/, '{ ').replace(/\}$/, ' }')}`);
  if (top.length) parts.push(top.join(',\n'));
  const wl = Object.entries(widgets || {}).map(([id, w]) => `    ${pad(JSON.stringify(id) + ':', 16)}{ "dir": ${pad(JSON.stringify(w.dir) + ',', 28)}"port": ${w.port} }`);
  if (wl.length) parts.push(`  "widgets": {\n${wl.join(',\n')}\n  }`);
  if (pages) parts.push(`  "pages": [\n${pages.map(pg => `    { "name": ${JSON.stringify(pg.name)}, "items": [\n` +
    pg.items.map(it => `      { "widget": ${pad(JSON.stringify(it.widget) + ',', 16)}"x": ${pad(it.x + ',', 6)}"y": ${pad(it.y + ',', 5)}"w": ${pad(it.w + ',', 6)}"h": ${it.h} }`).join(',\n') + '\n    ] }').join(',\n')}\n  ]`);
  return `{\n${parts.join(',\n\n')}\n}\n`;
}

function saveSettings(all) { fs.writeFileSync(SETTINGS, JSON.stringify(all, null, 2) + '\n'); }

function readBody(req) {
  return new Promise((resolve, reject) => {
    let body = '';
    req.on('data', c => { body += c; if (body.length > 1e6) req.destroy(); });
    req.on('end', () => { try { resolve(body ? JSON.parse(body) : {}); } catch (e) { reject(e); } });
  });
}
const json = (res, code, obj) => { res.writeHead(code, { 'content-type': 'application/json', 'cache-control': 'no-store' }); res.end(JSON.stringify(obj)); };

// The widgets run on their own 127.0.0.1 ports, so they're other origins. Only those get CORS.
const widgetOrigin = req => { const o = req.headers.origin; return o && /^http:\/\/127\.0\.0\.1:\d+$/.test(o) ? o : null; };
const cors = req => (widgetOrigin(req) ? { 'access-control-allow-origin': widgetOrigin(req) } : {});
const jsonCors = (req, res, code, obj) => { res.writeHead(code, { 'content-type': 'application/json', 'cache-control': 'no-store', ...cors(req) }); res.end(JSON.stringify(obj)); };

// Filled in by main.js when it runs as the installed app.
let updateState = () => ({ supported: false });

async function dashHandler(req, res) {
  const p = req.url.split('?')[0];
  // Preflight for the Deck widget's button presses; nothing else answers one.
  if (req.method === 'OPTIONS' && p === '/api/deck/press' && widgetOrigin(req)) {
    res.writeHead(204, { ...cors(req), 'access-control-allow-methods': 'POST', 'access-control-allow-headers': 'content-type, x-edge-dashboard', 'access-control-max-age': '600' });
    return res.end();
  }
  if (req.method === 'GET') {
    if (p === '/api/deck') return jsonCors(req, res, 200, { config: deck.load(), ...deck.current(), lights: liveState() });
    if (p === '/api/update') return json(res, 200, updateState());
    if (p === '/api/battery') return json(res, 200, deck.battery.list());
    if (p === '/api/deck/icons') return json(res, 200, deck.iconList());
    if (p === '/api/fps') return jsonCors(req, res, 200, fps.read());
    if (p === '/api/mute-lights') {
      let list = [], error = null;
      try { list = await deck.lights.colorLights(); } catch (e) { error = e.message; }
      return json(res, 200, { ...muteLights.status(), lights: list, error });
    }
    if (p === '/api/lights/catalog') return json(res, 200, { ...(await deck.lights.catalog()), obs: deck.lights.obs.status() });
    if (p.startsWith('/deck-icon/')) {
      const file = deck.icon(decodeURIComponent(p.slice('/deck-icon/'.length)));
      if (!file) { res.writeHead(404); return res.end(); }
      return sendFile(res, file);
    }
    if (p === '/' || p === '/index.html') return sendFile(res, path.join(__dirname, 'dashboard.html'));
    if (p === '/settings') return sendFile(res, path.join(__dirname, 'settings.html'));
    if (p === '/deck-editor.js') return sendFile(res, path.join(__dirname, 'deck-editor.js'));
    if (p === '/deck-icon-suggest.js') return sendFile(res, path.join(__dirname, 'deck-icon-suggest.js'));
    if (p === '/layout-editor.js') return sendFile(res, path.join(__dirname, 'layout-editor.js'));
    if (p === '/layout.json') return json(res, 200, loadLayout());   // yours + widgets.json, put together
    if (p === '/api/widgets') return json(res, 200, widgetList(loadLayout()).map(w => { try { return readProps(w); } catch (e) { return { id: w.id, name: w.id, props: [], groups: [], error: e.message }; } }));
    if (p === '/api/settings') return json(res, 200, loadSettings());
    if (p === '/api/sensors') {
      // Read by the widgets (their own 127.0.0.1 ports), so allow those origins.
      const origin = req.headers.origin;
      const r = await sensors.read();
      res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store',
        ...(origin && /^http:\/\/127\.0\.0\.1:\d+$/.test(origin) ? { 'access-control-allow-origin': origin } : {}) });
      return res.end(JSON.stringify({ ...r, labels: sensors.AUTO_LABELS }));
    }
    if (p === '/api/events') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive', ...cors(req) });
      res.write(': hi\n\n'); clients.add(res); req.on('close', () => clients.delete(res));
      return;
    }
  }
  if (req.method === 'POST' && p.startsWith('/api/')) {
    // Only our own pages may change things: they send this header, which other sites can't
    // send cross-origin without a CORS preflight we never answer.
    if (req.headers['x-edge-dashboard'] !== '1') { res.writeHead(403); return res.end(); }
    let body;
    try { body = await readBody(req); } catch { return json(res, 400, { error: 'bad json' }); }
    const m = /^\/api\/settings\/([\w-]+)$/.exec(p);
    if (m) {
      const id = m[1];
      if (!widgetList(loadLayout()).some(w => w.id === id)) return json(res, 404, { error: 'no such widget' });
      const all = loadSettings();
      all[id] = { ...(all[id] || {}), ...body };
      saveSettings(all);
      broadcast('settings', { id, settings: body });
      return json(res, 200, { ok: true });
    }
    if (p === '/api/import-icue') {
      try {
        const found = require('./import-icue').importSettings();
        const all = loadSettings();
        for (const [id, inst] of Object.entries(found)) { all[id] = { ...(all[id] || {}), ...inst.settings }; broadcast('settings', { id, settings: inst.settings }); }
        saveSettings(all);
        return json(res, 200, { ok: true, imported: Object.fromEntries(Object.entries(found).map(([id, i]) => [id, Object.keys(i.settings).length])) });
      } catch (e) { return json(res, 500, { error: e.message }); }
    }
    if (p === '/api/open-settings') { const opened = events.listenerCount('open-settings') > 0; events.emit('open-settings'); return json(res, 200, { opened }); }
    // Page switching, e.g. from a Stream Deck key: {"step": 1}, {"step": -1} or {"index": 0}
    if (p === '/api/page') { broadcast('page', typeof body.index === 'number' ? { index: body.index } : { step: body.step === -1 ? -1 : 1 }); return json(res, 200, { ok: true }); }
    // The one update button: checks, or installs what the last check found.
    if (p === '/api/update') { events.emit('update'); return json(res, 200, updateState()); }
    if (p === '/api/reload') { broadcast('reload', {}); return json(res, 200, { ok: true }); }
    // Layout editor: save the pages (which widget goes where). Widgets themselves stay as they are.
    if (p === '/api/layout') {
      const layout = loadLayout();
      const known = new Set(widgetList(layout).map(w => w.id));
      const W = (layout.screen || {}).width || 2560, Hh = (layout.screen || {}).height || 720;
      const pages = Array.isArray(body.pages) ? body.pages : null;
      if (!pages || !pages.length) return json(res, 400, { error: 'needs at least one page' });
      for (const pg of pages) {
        if (typeof pg.name !== 'string' || !Array.isArray(pg.items)) return json(res, 400, { error: 'bad page' });
        for (const it of pg.items) {
          if (!known.has(it.widget)) return json(res, 400, { error: `unknown widget "${it.widget}"` });
          for (const k of ['x', 'y', 'w', 'h']) if (!Number.isFinite(it[k]) || it[k] < 0) return json(res, 400, { error: 'bad position' });
          if (it.x + it.w > W || it.y + it.h > Hh) return json(res, 400, { error: `${it.widget} is off the screen` });
        }
      }
      // Only your part goes into layout.json; the widget list lives in widgets.json.
      const { widgets: _w, ...mine } = readJson(LAYOUT, null) || readJson(LAYOUT_EXAMPLE, {});
      mine.pages = pages.map(pg => ({ name: pg.name, items: pg.items.map(({ widget, x, y, w, h }) => ({ widget, x, y, w, h })) }));
      fs.writeFileSync(LAYOUT, layoutText(mine));
      broadcast('reload', {});
      return json(res, 200, { ok: true });
    }
    // Deck: run a saved button, by where it is. The body never carries keys or commands.
    if (p === '/api/deck/press') {
      try { await deck.press(String(body.profile), String(body.page), String(body.pos), body.value); return jsonCors(req, res, 200, { ok: true }); }
      catch (e) { return jsonCors(req, res, 400, { error: e.message }); }
    }
    // Deck: save the whole config, from the settings page (same origin only).
    if (p === '/api/deck') {
      if (req.headers.origin && widgetOrigin(req) && new URL(req.headers.origin).port !== String(DASH_PORT)) { res.writeHead(403); return res.end(); }
      try { deck.save(body); } catch (e) { return json(res, 400, { error: e.message }); }
      broadcast('deck-config', {});
      return json(res, 200, { ok: true });
    }
    if (p === '/api/deck/import-streamdeck') {
      try {
        const cfg = require('./import-streamdeck').importDecks();
        for (const pr of cfg.profiles) delete pr._notes;
        deck.save(cfg);
        broadcast('deck-config', {});
        return json(res, 200, { ok: true, profiles: cfg.profiles.map(p => p.name) });
      } catch (e) { return json(res, 500, { error: e.message }); }
    }
    // Pair with the Hue bridge: press its link button, then call this (it waits up to 30 s).
    // OBS WebSocket password / port, from the Deck settings page. The password is never sent back.
    if (p === '/api/mute-lights') return json(res, 200, muteLights.setConfig(body));
    if (p === '/api/mute-lights/test') { try { await muteLights.test(String(body.which)); return json(res, 200, { ok: true }); } catch (e) { return json(res, 200, { ok: false, error: e.message }); } }
    if (p === '/api/obs/config') { deck.lights.obs.setConfig(body); await new Promise(r => setTimeout(r, 1500)); return json(res, 200, deck.lights.obs.status()); }
    if (p === '/api/lights/discover') { try { await deck.lights.discover(); return json(res, 200, await deck.lights.catalog()); } catch (e) { return json(res, 500, { error: e.message }); } }
    if (p === '/api/lights/pair-hue') {
      try { return json(res, 200, { ok: await deck.lights.pairHue({ wait: 30000 }) }); } catch (e) { return json(res, 200, { ok: false, error: e.message }); }
    }
    if (p === '/api/deck/check-keys') {
      try { return json(res, 200, { ok: true, keys: deck.keysName(deck.parseKeys(body.keys)) }); } catch (e) { return json(res, 200, { ok: false, error: e.message }); }
    }
  }
  res.writeHead(404); res.end();
}

function listen(port, handler) {
  return new Promise((resolve, reject) => {
    const s = http.createServer(handler);
    s.once('error', reject);
    s.listen(port, '127.0.0.1', () => resolve(s));
  });
}

async function start(opts = {}) {
  ensureLayout();
  const layout = loadLayout();
  deck.init({ log: opts.log });
  fps.init({ log: opts.log, foreground: deck.foreground });
  muteLights.init({ log: opts.log });
  deck.onChange(s => broadcast('deck', s));
  deck.onVolume(v => broadcast('volume', v || {}));
  deck.lights.watch(() => broadcast('lights', liveState()));
  deck.battery.onChange(() => broadcast('lights', liveState()));
  const servers = [await listen(DASH_PORT, dashHandler)];
  for (const w of widgetList(layout)) servers.push(await listen(w.port, widgetHandler(w)));
  return { url: `http://127.0.0.1:${DASH_PORT}/`, servers };
}

module.exports = { start, events, broadcast, widgetList, loadLayout, layoutText, DASH_PORT, muteLights, setUpdateState: fn => { updateState = fn; } };

if (require.main === module) {
  start().then(r => console.log(`Edge dashboard on ${r.url}`), e => { console.error(e.message); process.exit(1); });
}
