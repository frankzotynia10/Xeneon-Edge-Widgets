// App launcher helper for the Xeneon Edge widget, on http/ws://localhost:6794.
//   ws  : widget sends {action:'config', ids:[appId...]} and {action:'launch', id}; gets {type:'state', state}
//   GET /icon/<key>.png : the app's icon (extracted once into ./icons)
// bridge.js does the Windows side, through edge-native.exe or launcher.ps1: Start-menu app list, icons, "is it open?",
// launch / bring to front.
// Only Start-menu apps can be launched (the id must be in that list).
'use strict';
const HOSTED = require.main !== module;

const fs = require('fs');
const path = require('path');
const http = require('http');
const { spawn } = require('child_process');
const { WebSocketServer } = require(require.resolve('ws', { paths: [__dirname, path.join(__dirname, '..', '..', 'teams-edge', 'helper')] }));
const { appLauncher, readConfig } = require('./bridge.js');

const DIR = __dirname;
const PORT = 6794;
const ICON_DIR = path.join(DIR, 'icons');
const LOG_PATH = path.join(DIR, 'helper.log');

function log(...args) {
  const line = `[${new Date().toISOString()}] ${args.join(' ')}`;
  if (!HOSTED) console.log(line);
  try {
    if (fs.existsSync(LOG_PATH) && fs.statSync(LOG_PATH).size > 500_000) fs.renameSync(LOG_PATH, LOG_PATH + '.old');
    fs.appendFileSync(LOG_PATH, line + '\n');
  } catch { /* ignore */ }
}

const config = readConfig(path.join(DIR, 'config.json'), log);   // optional; "native": false keeps edge-native.exe out of it
const launcher = appLauncher({
  dir: DIR, native: config.native, iconDir: ICON_DIR, exists: fs.existsSync, log, spawn, setTimeout, setInterval, clearInterval,
  watched: () => [...wss.clients].flatMap(c => c.ids || []), changed: broadcast
});

// ---------- widget server ----------
const wss = new WebSocketServer({ noServer: true });
function originAllowed(origin) {
  if (!origin || origin === 'null') return true;
  return !/^https?:\/\//i.test(origin) || /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/i.test(origin);
}
function stateFor(ids) {
  const out = {};
  for (const id of ids) {
    const a = launcher.app(id);
    if (!a) { out[id] = { missing: true }; continue; }
    const key = launcher.icon(id);
    out[id] = { name: a.name, icon: key && `/icon/${key}.png`, running: launcher.running(id) };
  }
  return { ready: launcher.count() > 0, apps: out };
}
function sendState(ws) { if (ws.readyState === 1) ws.send(JSON.stringify({ type: 'state', state: stateFor(ws.ids || []) })); }
function broadcast() { for (const c of wss.clients) sendState(c); }

wss.on('connection', (ws, req) => {
  ws.ids = [];
  ws.on('message', raw => {
    let m; try { m = JSON.parse(raw); } catch { return; }
    if (m.action === 'config' && Array.isArray(m.ids)) {
      ws.ids = m.ids.filter(x => typeof x === 'string' && x).slice(0, 32);
      launcher.watch(); sendState(ws);
    } else if (m.action === 'launch' && typeof m.id === 'string') {
      const a = launcher.app(m.id);
      if (!a) return log('Refused launch of unknown app:', m.id);
      log('Launch:', a.name);
      launcher.launch(m.id);
    } else if (m.action === 'refreshApps') launcher.refresh();
  });
  ws.on('close', () => launcher.watch());
});

function serveIcon(req, res, key) {
  if (!/^[0-9a-f]{16}$/.test(key)) { res.writeHead(404); return res.end(); }
  fs.readFile(path.join(ICON_DIR, key + '.png'), (e, d) => {
    if (e) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'max-age=86400', 'access-control-allow-origin': '*' });
    res.end(d);
  });
}
for (const host of ['127.0.0.1', '::1']) {
  const srv = http.createServer((req, res) => {
    if (!originAllowed(req.headers.origin)) { res.writeHead(403); return res.end(); }
    const m = /^\/icon\/([0-9a-f]+)\.png$/.exec((req.url || '').split('?')[0]);
    if (m) return serveIcon(req, res, m[1]);
    res.writeHead(200, { 'content-type': 'text/plain' }); res.end('launcher-edge helper ok');
  });
  srv.on('upgrade', (req, socket, head) => {
    if (!originAllowed(req.headers.origin)) { socket.destroy(); return; }
    wss.handleUpgrade(req, socket, head, ws => wss.emit('connection', ws, req));
  });
  srv.on('error', e => {
    if (e.code === 'EADDRINUSE') { log(`Port ${PORT} on ${host} already in use`); if (!HOSTED) process.exit(0); return; }
    if (e.code === 'EADDRNOTAVAIL' || e.code === 'EAFNOSUPPORT') return;
    log('Server error:', e.message);
  });
  srv.listen(PORT, host, () => log(`Listening on ${host}:${PORT}`));
}

launcher.start();

if (!HOSTED) process.on('uncaughtException', e => { log('Crashed:', (e && e.stack) || String(e)); process.exit(1); });
module.exports = { stop: launcher.stop };
