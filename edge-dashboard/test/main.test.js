'use strict';
// main.js, the mouse lock and staying in front: its own text runs here with an Electron, a server and processes that are made up. No
// window is opened, no process started and no mouse kept off anything. Its files (layout.json, prefs.json,
// dashboard.log) are in a folder of their own.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { EventEmitter } = require('node:events');

const DASH = path.resolve(__dirname, '..');
const MAIN = fs.readFileSync(path.join(DASH, 'main.js'), 'utf8');
const folders = [];
test.after(() => { for (const dir of folders) fs.rmSync(dir, { recursive: true, force: true }); });

// Runs main.js up to where it waits for something to happen. `exe`: whether edge-native.exe is there. `layout` and
// `prefs`: what is in those files. `argv`: what the dashboard was started with.
async function dashboard({ exe = true, layout = {}, prefs, argv = [] } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-main-'));
  folders.push(root);
  const dir = path.join(root, 'edge-dashboard'), exeFile = path.join(root, 'edge-native', 'edge-native.exe');
  for (const d of [dir, path.dirname(exeFile)]) fs.mkdirSync(d);
  if (exe) fs.writeFileSync(exeFile, '');
  fs.writeFileSync(path.join(dir, 'layout.json'), JSON.stringify(layout));
  const prefsFile = path.join(dir, 'prefs.json');
  if (prefs !== undefined) fs.writeFileSync(prefsFile, prefs);

  const k = { dir, exe: exeFile, spawned: [], timers: [], every: [], quits: 0 };
  const nothing = () => {};
  const app = Object.assign(new EventEmitter(), { requestSingleInstanceLock: () => true, whenReady: () => Promise.resolve(), getAppPath: () => dir, quit: () => { k.quits++; } });
  class Window extends EventEmitter { constructor() { super(); this.webContents = new EventEmitter(); k.window = this; } }
  for (const name of ['setMenuBarVisibility', 'setAlwaysOnTop', 'setBounds', 'loadURL']) Window.prototype[name] = nothing;
  class Tray extends EventEmitter { setToolTip() {} setContextMenu(menu) { k.menu = menu; } popUpContextMenu() {} }
  const display = { size: { width: 2560, height: 720 }, scaleFactor: 1, bounds: { x: 0, y: 1440, width: 2560, height: 720 } };
  const fakes = {
    electron: { app, BrowserWindow: Window, Tray, Menu: { buildFromTemplate: items => items }, globalShortcut: { register: () => true, unregisterAll: nothing },
      screen: Object.assign(new EventEmitter(), { getAllDisplays: () => [display], getPrimaryDisplay: () => display }), shell: {}, nativeImage: { createFromPath: nothing } },
    './server': { start: async () => ({ url: 'http://127.0.0.1:1/' }), events: new EventEmitter(), setUpdateState: nothing, broadcast: nothing, muteLights: { stop: async () => {} } },
    './stay-in-front': { EVERY: 500, stayInFront: options => () => { k.keptInFront = options.window(); } },
    child_process: {
      execFile: (file, args, options, done) => done(new Error('not here')),
      spawn: (file, args, options) => {
        const child = Object.assign(new EventEmitter(), { file, args, options, alive: true, pid: 7000 + k.spawned.length, stdin: new EventEmitter(), stdout: new EventEmitter(), stderr: new EventEmitter(),
          kill() { child.killed = true; return true; } });
        k.spawned.push(child);
        return child;
      }
    }
  };
  const load = name => fakes[name] || require(name.startsWith('.') ? path.join(DASH, name) : name);
  const process_ = { argv: ['electron', '.', ...argv], env: {}, execPath: 'electron.exe', on: nothing, exit: nothing, stdout: { write: nothing } };
  const names = { require: load, module: { exports: {} }, __dirname: dir, __filename: path.join(dir, 'main.js'), process: process_,
    setTimeout: (fn, ms) => { k.timers.push({ fn, ms }); return k.timers.length; }, clearTimeout: nothing, setInterval: (fn, ms) => { k.every.push({ fn, ms }); } };
  new Function(...Object.keys(names), MAIN)(...Object.values(names));
  k.settle = () => new Promise(resolve => setImmediate(resolve));
  await k.settle();

  k.log = () => fs.readFileSync(path.join(dir, 'dashboard.log'), 'utf8').split('\n').filter(l => /mouse lock/i.test(l)).map(l => l.replace(/^\[[^\]]*\] /, ''));
  k.label = () => k.menu.find(item => /^Mouse lock: /.test(item.label)).label;
  k.box = () => k.menu.find(item => item.label === 'Mouse lock');
  // A click on the tray's checkbox: Electron has changed it by the time it calls.
  k.click = checked => k.box().click({ checked });
  k.ends = (child, code = 1) => { child.alive = false; child.emit('exit', code); };
  k.saved = () => JSON.parse(fs.readFileSync(prefsFile, 'utf8'));
  k.quit = () => app.emit('before-quit', { preventDefault: nothing });
  return k;
}
const scriptArgs = (k, width, height) => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(k.dir, 'mouse-lock.ps1'), '-Width', width, '-Height', height];

test('the dashboard starts the mouse lock on the exe, for the Edge\'s size or the one in layout.json', async () => {
  const k = await dashboard();
  assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [[k.exe, ['mouselock', '--width', '2560', '--height', '720']]]);
  k.spawned[0].stdout.emit('data', Buffer.from('Edge at 0,1440 to 2560,2160\n'));
  assert.deepEqual(k.log(), ['Started mouse lock (pid 7000) via edge-native', 'Mouse lock: Edge at 0,1440 to 2560,2160']);
  assert.equal(k.label(), 'Mouse lock: on');
  assert.deepEqual([k.box().checked, k.box().enabled], [true, true]);
  const other = await dashboard({ layout: { screen: { width: 1920, height: 480 } } });
  assert.deepEqual(other.spawned[0].args, ['mouselock', '--width', '1920', '--height', '480']);
});

test('without the exe, with "native": false, or for a size the exe does not take, it is the script with the arguments it always had', async () => {
  for (const options of [{ exe: false }, { prefs: '{ "native": false }' }, { prefs: '\uFEFF{ "mouseLock": true, "native": false }' }]) {
    const k = await dashboard(options);
    assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [['powershell.exe', scriptArgs(k, '2560', '720')]], JSON.stringify(options));
    assert.deepEqual(k.log(), ['Started mouse lock (pid 7000) via powershell']);
  }
  const k = await dashboard({ layout: { screen: { width: '1920', height: 480.5 } } });
  assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [['powershell.exe', scriptArgs(k, '1920', '480.5')]]);
});

test('a prefs.json that can\'t be read is said so, and the exe runs', async () => {
  const k = await dashboard({ prefs: '{ "native": fal' });
  assert.equal(k.spawned[0].file, k.exe);
  assert.match(k.log()[0], /^Mouse lock: prefs\.json can't be read, so "native" in it counts for nothing: ./);
});

test('in dev mode, or turned off in layout.json or prefs.json, nothing is started', async () => {
  for (const options of [{ argv: ['--dev'] }, { layout: { mouseLock: false } }, { prefs: '{ "mouseLock": false }' }]) {
    const k = await dashboard(options);
    assert.deepEqual(k.spawned, [], JSON.stringify(options));
    assert.deepEqual(k.log(), []);
    assert.equal(k.label(), options.argv ? 'Mouse lock: off in dev mode' : 'Mouse lock: off');
    assert.deepEqual([k.box().checked, k.box().enabled], options.argv ? [true, false] : [false, true]);
  }
  // prefs.json goes before layout.json. The smoke test in CI turns it on that way.
  const k = await dashboard({ layout: { mouseLock: false }, prefs: '{ "mouseLock": true }' });
  assert.equal(k.spawned.length, 1);
});

test('the dashboard\'s window is kept in front (stay-in-front.js), and the preview of dev mode is not', async () => {
  const k = await dashboard();
  assert.deepEqual(k.every.map(e => e.ms), [500]);
  k.every[0].fn();
  assert.ok(k.window && k.keptInFront === k.window);
  k.window.emit('closed'); k.every[0].fn();
  assert.equal(k.keptInFront, null);
  assert.deepEqual((await dashboard({ argv: ['--dev'] })).every, []);
});

test('the tray turns it off and on, keeps the choice, and shows whether it runs', async () => {
  const k = await dashboard({ prefs: '{ "other": ["kept"] }' });
  k.click(false);
  assert.ok(k.spawned[0].killed);
  assert.deepEqual(k.saved(), { other: ['kept'], mouseLock: false });
  k.ends(k.spawned[0], null);
  assert.deepEqual([k.label(), k.box().checked], ['Mouse lock: off', false]);
  assert.ok(!k.timers.some(t => t.ms === 3000));
  k.click(true);
  assert.equal(k.spawned.length, 2);
  assert.deepEqual([k.label(), k.box().checked], ['Mouse lock: on', true]);
  assert.deepEqual(k.saved(), { other: ['kept'], mouseLock: true });
  // Off and on before the old one is gone: the next one waits for it.
  k.click(false); k.click(true);
  assert.equal(k.spawned.length, 2);
  k.ends(k.spawned[1], null);
  assert.equal(k.spawned.length, 3);
  assert.equal(k.label(), 'Mouse lock: on');
  assert.deepEqual(k.log(), [0, 1, 2].flatMap(i => [`Started mouse lock (pid ${7000 + i}) via edge-native`, 'Mouse lock stopped']).slice(0, 5));
});

test('one that stops by itself is back after 3 seconds, for the size that layout.json has by then', async () => {
  const k = await dashboard();
  k.ends(k.spawned[0], 1);
  assert.equal(k.label(), 'Mouse lock: off');
  assert.equal(k.box().checked, true);   // the choice, not whether it runs: a click now has to turn it off
  assert.equal(k.log().at(-1), 'Mouse lock exited (1), restarting in 3 s');
  fs.writeFileSync(path.join(k.dir, 'layout.json'), '{ "screen": { "width": 1920, "height": 480 } }');
  const due = k.timers.filter(t => t.ms === 3000);
  assert.equal(due.length, 1);
  due[0].fn();
  assert.deepEqual(k.spawned[1].args, ['mouselock', '--width', '1920', '--height', '480']);
  assert.equal(k.label(), 'Mouse lock: on');
});

test('quitting stops it, and nothing starts it again', async () => {
  const k = await dashboard();
  k.quit();
  assert.ok(k.spawned[0].killed);
  k.quit();   // Electron asks again after the lights were put back
  k.ends(k.spawned[0], null);
  await k.settle();
  assert.equal(k.spawned.length, 1);
  assert.deepEqual(k.log(), ['Started mouse lock (pid 7000) via edge-native', 'Mouse lock stopped']);
  // Also when a restart was due.
  const due = await dashboard();
  due.ends(due.spawned[0], 1);
  due.quit();
  due.timers.filter(t => t.ms === 3000).forEach(t => t.fn());
  assert.equal(due.spawned.length, 1);
});
