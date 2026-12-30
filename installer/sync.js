// Puts the shipped files into the working folder (%LOCALAPPDATA%\EdgeDashboard). The app runs from there, because
// updates replace the install folder, while layout.json, config.json, tokens and the rest live next to the code.
'use strict';
const fs = require('fs');
const path = require('path');

// What's yours: git-ignored files that a checkout of the repo has and the installer doesn't.
const HELPER = ['config.json', 'token.json', 'settings.json', 'graph.json', 'graph-accounts.json', 'art-cache', 'icons'];
const YOURS = [
  ...['discord', 'apple-music', 'notifications', 'teams', 'homelab', 'launcher', 'claude'].flatMap(w => HELPER.map(f => `${w}-edge/helper/${f}`)),
  'edge-helper/sleep.json', 'launcher-edge/widget', 'launcher-edge/app-launcher.icuewidget',
  ...['layout.json', 'settings.json', 'prefs.json', 'deck.json', 'deck-icons', 'lights.json', 'obs.json', 'mute-lights.json', 'mute-lights.saved.json'].map(f => `edge-dashboard/${f}`),
];

function walk(dir, base = '') {
  return fs.readdirSync(path.join(dir, base), { withFileTypes: true }).flatMap(e => {
    const rel = base ? `${base}/${e.name}` : e.name;
    return e.isDirectory() ? walk(dir, rel) : [rel];
  });
}
const same = (a, b) => { try { return fs.statSync(a).size === fs.statSync(b).size && fs.readFileSync(a).equals(fs.readFileSync(b)); } catch { return false; } };

// Copies new and changed files, and removes ones an earlier version shipped and this one doesn't.
// `before` is that version's file list. Returns this one's.
function syncFiles(from, to, before = []) {
  const now = walk(from).map(f => ({ src: path.join(from, f), rel: f.replace('_node_modules/', 'node_modules/') }));
  for (const { src, rel } of now) {
    const dst = path.join(to, rel);
    if (same(src, dst)) continue;
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    fs.copyFileSync(src, dst);
  }
  const keep = new Set(now.map(f => f.rel));
  for (const rel of before) {
    const f = path.resolve(to, rel);
    if (!keep.has(rel) && f.startsWith(path.resolve(to) + path.sep)) fs.rmSync(f, { force: true });
  }
  return [...keep];
}

// Copies your files from an old checkout. Never overwrites one that's already there; the checkout stays as it is.
function bringYours(old, to) {
  const got = [];
  for (const rel of YOURS) {
    const src = path.join(old, rel), dst = path.join(to, rel);
    if (!fs.existsSync(src) || fs.existsSync(dst)) continue;
    // Under another name first, so a copy that's cut short never passes for the real thing.
    const tmp = `${dst}.copying`;
    fs.rmSync(tmp, { recursive: true, force: true });
    fs.cpSync(src, tmp, { recursive: true });
    fs.renameSync(tmp, dst);
    got.push(rel);
  }
  return got;
}

module.exports = { syncFiles, bringYours, YOURS };
