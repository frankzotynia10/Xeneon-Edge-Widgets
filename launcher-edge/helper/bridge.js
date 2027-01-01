// What the App launcher knows about the apps, and the bridge it knows it from: the process that does the Windows side
// (Start menu apps, icons, "is it open?", launch / bring to front). It is edge-native.exe (edge-native launcher) or,
// without it, the PowerShell script launcher.ps1: both take and print the same JSON lines. launcherBridge
// (edge-helper/native.js) picks which one runs, starts it, and starts it again when it stops. index.js has the web side.
'use strict';
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const readline = require('readline');
const { launcherBridge } = require('../../edge-helper/native.js');

const APPS_EVERY_MS = 30 * 60_000;   // newly installed apps are picked up this often
const ICON_TRIES = 5;                // an icon that this many bridges stopped at is given up on

const lower = id => String(id).toLowerCase();
const iconKey = id => crypto.createHash('sha1').update(lower(id)).digest('hex').slice(0, 16);

// config.json is optional. One that is there and can't be read is said so, and counts for nothing. A byte order mark,
// which Notepad and PowerShell can put in front, is no reason.
function readConfig(file, log) {
  if (!fs.existsSync(file)) return {};
  try {
    const config = JSON.parse(fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, ''));
    if (config === null || typeof config !== 'object') throw new Error('it is not an object');
    return config;
  } catch (e) { log(`config.json can't be read, so nothing in it counts: ${e.message}`); return {}; }
}

// Takes launcherBridge's options but `stopping` and `started`, and:
//   iconDir    the folder the icons are saved in
//   watched()  the ids of all apps on the widgets right now
//   changed()  called when something about an app changed
//   setInterval, clearInterval   handed in like setTimeout, so tests can fake them
// Returns:
//   start()        starts the bridge, and asks for the apps now and every 30 minutes
//   stop()         stops it for good
//   app(id)        what Windows says about an app, { id, name, target }, or undefined when it's not in the Start menu
//   count()        how many apps there are
//   running(id)    whether it's open
//   icon(id)       the key of its icon file, or '' while there is none
//   watch()        call when watched() changed: gets the icons that are missing, and reports on those apps from now on
//   refresh()      reads the Start menu again
//   launch(id)     opens it or brings it to the front
function appLauncher({ iconDir, watched, changed, setInterval, clearInterval, ...options }) {
  for (const [k, v] of Object.entries({ watched, changed, setInterval, clearInterval })) if (typeof v !== 'function') throw new TypeError(`appLauncher: option "${k}" must be a function`);
  const { log, exists } = options;
  let apps = new Map();          // lower(id) -> { id, name, target }
  let open = new Set();          // lower(id)
  const icons = new Map();       // key -> 'ok' | 'pending' | 'fail'
  const lost = new Map();        // key -> how many bridges stopped while it was the next one to be answered
  let stopping = false, timer = null;
  let queue = [];                // what is to be sent once there is a bridge

  const bridge = launcherBridge({ ...options, stopping: () => stopping, started });

  function write(child, o) { child.stdin.write(JSON.stringify(o) + '\n'); }
  function send(o) {
    const child = bridge.child();
    // A process without a pid is one that could not be launched, which Node has yet to report.
    if (child && child.pid !== undefined && child.stdin.writable) write(child, o);
    else queue.push(o);
  }

  function started(child) {
    readline.createInterface({ input: child.stdout }).on('line', onLine);
    readline.createInterface({ input: child.stderr }).on('line', l => { if (l.trim()) log('bridge stderr:', l.trim()); });
    // It can't answer any more: what it was asked for is asked again, of the next one, as soon as that has the apps.
    child.on('exit', () => {
      const waiting = new Set(queue.filter(o => o.cmd === 'icon').map(o => iconKey(o.id)));
      // A bridge does one thing after the other, so only the first one without an answer can be what stopped it. That one
      // is not asked for forever.
      let first = true;
      for (const [key, state] of icons) {
        if (state !== 'pending' || waiting.has(key)) continue;
        const times = (lost.get(key) || 0) + (first ? 1 : 0);
        if (first) lost.set(key, times);
        first = false;
        if (times < ICON_TRIES) icons.delete(key); else icons.set(key, 'fail');
      }
    });
    write(child, { cmd: 'apps' });
    for (const o of queue.splice(0)) write(child, o);
    sendWatch();
  }

  function onLine(line) {
    let m; try { m = JSON.parse(line); } catch { return; }
    if (m === null) return;
    if (m.type === 'log') return log('bridge:', m.msg);
    if (m.type === 'apps') {
      apps = new Map((m.apps || []).map(a => [lower(a.id), a]));
      log(`${apps.size} Start menu apps`);
      watch(); changed();
    } else if (m.type === 'icon') {
      icons.set(iconKey(m.id), m.ok ? 'ok' : 'fail'); changed();
    } else if (m.type === 'running') {
      open = new Set((m.ids || []).map(lower)); changed();
    }
  }

  function ensureIcon(id) {
    const a = apps.get(lower(id)); if (!a) return;
    const key = iconKey(a.id), file = path.join(iconDir, key + '.png');
    if (icons.has(key)) return;
    if (exists(file)) { icons.set(key, 'ok'); return; }
    icons.set(key, 'pending');
    send({ cmd: 'icon', id: a.id, out: file });
  }
  function sendWatch() { send({ cmd: 'watch', ids: [...new Set(watched())] }); }
  function watch() {
    for (const id of watched()) ensureIcon(id);
    sendWatch();
  }
  const refresh = () => send({ cmd: 'apps' });

  return {
    start() { timer = setInterval(refresh, APPS_EVERY_MS); bridge.start(); },
    stop() {
      stopping = true;
      clearInterval(timer);
      const child = bridge.child();
      if (child) { try { child.stdin.end(); child.kill(); } catch { /* ignore */ } }
    },
    app: id => apps.get(lower(id)),
    count: () => apps.size,
    running: id => open.has(lower(id)),
    icon: id => { const key = iconKey(id); return icons.get(key) === 'ok' ? key : ''; },
    watch, refresh,
    launch: id => send({ cmd: 'launch', id })
  };
}

module.exports = { appLauncher, readConfig };
