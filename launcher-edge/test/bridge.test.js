'use strict';
// The App launcher's side of its bridge, with processes and timers that are made up: nothing is started or opened.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { appLauncher, readConfig } = require('../helper/bridge');
const { fakes, epipe } = require('./fakes');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DIR = path.join(ROOT, 'launcher-edge', 'helper');
const EXE = path.join(ROOT, 'edge-native', 'edge-native.exe');
const ICONS = path.join(DIR, 'icons');
const SCRIPT_ARGS = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, 'launcher.ps1')];
const APPS = [{ id: 'Maker.Notes!App', name: 'Notes', target: '' }, { id: 'Chat', name: 'Chät', target: 'C:\\Chat\\chat.exe' }, { id: 'Paint', name: 'Paint', target: '' }];
const LIST = { type: 'apps', apps: APPS };
const apps = { cmd: 'apps' };
const watch = (...ids) => ({ cmd: 'watch', ids });
const launch = id => ({ cmd: 'launch', id });
const iconsAsked = child => child.lines.filter(l => l.cmd === 'icon').map(l => l.id);

// `k.files` are the files that exist, `k.ids` the apps on the widgets. The rest is in fakes.js.
function setup({ files = [EXE], native, ids = [] } = {}) {
  const k = Object.assign(fakes(), { files: [...files], ids, logs: [], changes: 0 });
  k.options = {
    dir: DIR, native, iconDir: ICONS, exists: p => k.files.includes(p), log: (...a) => k.logs.push(a.join(' ')), now: () => k.time,
    spawn: k.spawn, setTimeout: k.setTimeout, setInterval: k.setInterval, clearInterval: k.clearInterval, watched: () => k.ids, changed: () => { k.changes++; }
  };
  k.launcher = appLauncher(k.options);
  return k;
}
async function running(options) {
  const k = setup(options);
  k.launcher.start();
  await k.says(k.spawned[0], LIST);
  return k;
}

test('start: the exe runs, and is asked for the apps and then told what to watch', () => {
  const k = setup({ ids: ['Chat', 'Paint', 'Chat'] });
  k.launcher.start();
  const [child] = k.spawned;
  assert.deepEqual([child.file, child.args, child.options], [EXE, ['launcher'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
  assert.deepEqual(child.lines, [apps, watch('Chat', 'Paint')]);
  // The line that CI looks for in the installed helper's log (installer/smoke-test.ps1).
  assert.deepEqual(k.logs, ['Started app launcher bridge (pid 8000) via edge-native']);
});

test('start: without the exe, or with native: false, the script runs as it always did and is asked the same', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const k = setup({ ...options, ids: ['Chat'] });
    k.launcher.start();
    const [child] = k.spawned;
    assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', SCRIPT_ARGS, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(child.lines, [apps, watch('Chat')]);
    assert.deepEqual(k.logs, ['Started app launcher bridge (pid 8000) via powershell']);
  }
});

test('the apps are asked for again every 30 minutes', () => {
  const k = setup();
  k.launcher.start();
  assert.deepEqual(k.intervals.map(i => [i.ms, i.on]), [[30 * 60 * 1000, true]]);
  k.spawned[0].lines.length = 0;
  k.intervals[0].fn();
  assert.deepEqual(k.spawned[0].lines, [apps]);
  k.launcher.refresh();
  assert.deepEqual(k.spawned[0].lines, [apps, apps]);
});

test('what the bridge says about the apps is known, whatever the case of an id', async () => {
  const k = setup({ ids: ['chat'] });
  k.launcher.start();
  assert.equal(k.launcher.count(), 0);
  assert.equal(k.launcher.app('Chat'), undefined);
  const [child] = k.spawned;
  await k.says(child, { type: 'log', msg: 'App launcher bridge started' }, LIST);
  assert.deepEqual(k.logs.slice(1), ['bridge: App launcher bridge started', '3 Start menu apps']);
  assert.equal(k.launcher.count(), 3);
  assert.deepEqual(k.launcher.app('CHAT'), APPS[1]);
  assert.equal(k.launcher.app('gone'), undefined);
  assert.equal(k.changes, 1);
  // After the list: the icons that are missing, and the watch list again.
  assert.deepEqual(child.lines.slice(2), [{ cmd: 'icon', id: 'Chat', out: child.lines[2].out }, watch('chat')]);
  await k.says(child, { type: 'running', ids: ['chat'] });
  assert.deepEqual([k.launcher.running('Chat'), k.launcher.running('Paint'), k.changes], [true, false, 2]);
  await k.says(child, { type: 'running', ids: [] });
  assert.deepEqual([k.launcher.running('Chat'), k.changes], [false, 3]);
  k.launcher.launch('Chat');
  assert.deepEqual(child.lines.at(-1), launch('Chat'));
});

test('a line that is no message changes nothing, and stderr goes to the log', async () => {
  const k = await running();
  const logs = k.logs.length;
  await k.says(k.spawned[0], 'hello', '', 'null', '5', '{"type":"other"}', '{"type":"running"');
  assert.deepEqual([k.logs.length, k.changes, k.launcher.count()], [logs, 1, 3]);
  k.spawned[0].stderr.write('edge-native: odd\n\n');
  await k.settle();
  assert.deepEqual(k.logs.slice(logs), ['bridge stderr: edge-native: odd']);
});

test('an icon is asked for once, into the icons folder, and is there when the bridge says so', async () => {
  const k = await running({ ids: ['Chat', 'Paint', 'gone'] });
  const [child] = k.spawned;
  const [chat, paint] = child.lines.filter(l => l.cmd === 'icon');
  assert.deepEqual([chat.id, paint.id], ['Chat', 'Paint']);
  for (const { out } of [chat, paint]) { assert.equal(path.dirname(out), ICONS); assert.match(path.basename(out), /^[0-9a-f]{16}\.png$/); }
  // The same file name as before there was an exe, so that the icons that are there stay in use: sha1 of the id.
  assert.equal(path.basename(chat.out), '7ecde348ff9cda2c.png');
  assert.deepEqual([k.launcher.icon('Chat'), k.launcher.icon('Paint')], ['', '']);
  const changes = k.changes;
  await k.says(child, { type: 'icon', id: 'Chat', ok: true }, { type: 'icon', id: 'Paint', ok: false });
  assert.equal(k.launcher.icon('CHAT'), path.basename(chat.out, '.png'));
  assert.equal(k.launcher.icon('Paint'), '');
  assert.equal(k.changes, changes + 2);
  // Neither is asked for again, also not one that failed.
  k.launcher.watch();
  await k.says(child, LIST);
  assert.deepEqual(iconsAsked(child), ['Chat', 'Paint']);
});

test('an icon that is already in the folder is not asked for', async () => {
  const k = setup({ ids: ['Chat'], files: [EXE, path.join(ICONS, '7ecde348ff9cda2c.png')] });
  k.launcher.start();
  await k.says(k.spawned[0], LIST);
  assert.equal(k.launcher.icon('chat'), '7ecde348ff9cda2c');
  assert.deepEqual(iconsAsked(k.spawned[0]), []);
});

test('a bridge that stops is started again after 3 seconds, and gets the watch list of that moment', async () => {
  const k = await running({ ids: ['Chat'] });
  k.ends(k.spawned[0], 7);
  assert.equal(k.logs.at(-1), 'App launcher bridge exited (code 7), restarting in 3s');
  assert.deepEqual([k.spawned.length, k.timers.map(t => t.ms)], [1, [3000]]);
  k.ids = ['Paint'];
  k.tick();
  assert.equal(k.spawned.length, 2);
  assert.deepEqual(k.spawned[1].lines, [apps, watch('Paint')]);
  // What was known stays in the meantime.
  assert.equal(k.launcher.count(), 3);
});

test('what is asked while there is no bridge is sent to the next one, in the same order, before the watch list', async () => {
  const k = await running();
  const before = k.spawned[0].lines.length;
  k.ends(k.spawned[0]);
  k.launcher.launch('Chat');
  k.ids = ['Paint'];
  k.launcher.watch();
  k.launcher.launch('Paint');
  k.launcher.refresh();
  k.ids = ['Chat'];
  k.tick();
  const [first, second] = k.spawned;
  assert.equal(first.lines.length, before);
  const icon = second.lines[2];
  assert.deepEqual([icon.cmd, icon.id], ['icon', 'Paint']);
  assert.deepEqual(second.lines, [apps, launch('Chat'), icon, watch('Paint'), launch('Paint'), apps, watch('Chat')]);
  // Once.
  k.ends(second);
  k.tick();
  assert.deepEqual(k.spawned[2].lines, [apps, watch('Chat')]);
});

test('what is asked while the exe turns out not to start goes to the script', () => {
  const k = setup({ ids: ['Chat'] });
  k.exe = 'nopid';
  k.launcher.start();
  k.launcher.launch('Chat');
  assert.deepEqual(k.spawned[0].lines, []);
  k.lateErrors.shift()();
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'script']);
  assert.deepEqual(k.spawned[1].lines, [apps, launch('Chat'), watch('Chat')]);
});

test('an exe that stops three times within 10 seconds of starting is replaced by the script', () => {
  const k = setup({ ids: ['Chat'] });
  k.launcher.start();
  for (let i = 0; i < 3; i++) { k.ends(k.live(), 1, 200); k.tick(); }
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.deepEqual(k.spawned[3].args, SCRIPT_ARGS);
  assert.deepEqual(k.spawned[3].lines, [apps, watch('Chat')]);
});

test('a line written to a bridge that has just died does not end the helper', async () => {
  const k = await running();
  const [child] = k.spawned;
  k.dies(child);
  k.launcher.launch('Chat');
  k.launcher.refresh();
  assert.doesNotThrow(() => { child.stdin.emit('error', epipe()); child.stdin.emit('error', epipe()); });
  assert.equal(k.logs.filter(l => l === 'App launcher bridge: a line written to it was lost: write EPIPE').length, 1);
  k.ends(child);
  k.tick();
  assert.deepEqual(k.spawned[1].lines, [apps, watch()]);
});

test('an icon that a bridge took with it is asked for again, of the next one, once that has the apps', async () => {
  for (const lost of [false, true]) {
    const k = await running();
    if (lost) k.dies(k.spawned[0]);
    k.ids = ['Chat', 'Paint'];
    k.launcher.watch();
    if (!lost) { assert.deepEqual(iconsAsked(k.spawned[0]), ['Chat', 'Paint']); await k.says(k.spawned[0], { type: 'icon', id: 'Chat', ok: true }); }
    k.ends(k.spawned[0]);
    k.tick();
    assert.deepEqual(iconsAsked(k.spawned[1]), []);
    await k.says(k.spawned[1], LIST);
    assert.deepEqual(iconsAsked(k.spawned[1]), lost ? ['Chat', 'Paint'] : ['Paint']);
    await k.says(k.spawned[1], LIST, { type: 'icon', id: 'Paint', ok: true });
    assert.notEqual(k.launcher.icon('Paint'), '');
    assert.deepEqual(iconsAsked(k.spawned[1]), lost ? ['Chat', 'Paint'] : ['Paint']);
  }
});

test('an icon that waits for the next bridge is not asked for twice', async () => {
  const k = await running();
  k.spawned[0].stdin.writable = false;   // Node knows that it is going, and has not said so yet
  k.ids = ['Chat'];
  k.launcher.watch();
  k.ends(k.spawned[0]);
  k.tick();
  await k.says(k.spawned[1], LIST);
  assert.deepEqual(iconsAsked(k.spawned[1]), ['Chat']);
});

test('an icon that five bridges did not survive is given up on, and the others are not', async () => {
  // Chat is the one that stops them: what was asked for after it was never begun, and what came before it was answered.
  const k = setup({ ids: ['Maker.Notes!App', 'Chat', 'Paint'] });
  k.launcher.start();
  for (let i = 0; i < 5; i++) {
    await k.says(k.live(), LIST);
    assert.deepEqual(iconsAsked(k.live()), i ? ['Chat', 'Paint'] : ['Maker.Notes!App', 'Chat', 'Paint'], `bridge ${i + 1}`);
    if (!i) await k.says(k.live(), { type: 'icon', id: 'Maker.Notes!App', ok: true });
    k.ends(k.live());
    k.tick();
  }
  await k.says(k.live(), LIST);
  assert.deepEqual(iconsAsked(k.live()), ['Paint']);
  await k.says(k.live(), { type: 'icon', id: 'Paint', ok: true });
  assert.notEqual(k.launcher.icon('Paint'), '');
  assert.equal(k.launcher.icon('Chat'), '');
});

test('stop: the bridge is told and killed, and neither started nor asked for anything again', async () => {
  const k = await running({ ids: ['Chat'] });
  const [child] = k.spawned;
  k.launcher.stop();
  assert.deepEqual([child.stdin.ended, child.kills, k.intervals[0].on], [true, 1, false]);
  k.ends(child, null);
  assert.deepEqual([k.spawned.length, k.timers.length], [1, 0]);
  assert.ok(!k.logs.some(l => /exited/.test(l)));
});

test('stop: during the 3 seconds before a restart nothing is started any more', async () => {
  const k = await running();
  k.ends(k.spawned[0]);
  k.launcher.stop();
  k.tick();
  assert.equal(k.spawned.length, 1);
});

test('a missing or misspelled option is refused', () => {
  const { options } = setup();
  for (const name of ['watched', 'changed', 'setInterval', 'clearInterval']) assert.throws(() => appLauncher({ ...options, [name]: undefined }), new RegExp(`appLauncher: option "${name}" must be a function`));
  const { native: _, ...withoutNative } = options;
  assert.throws(() => appLauncher(withoutNative), /launcherBridgeChooser: option "native" is missing/);
  assert.throws(() => appLauncher({ ...options, nativ: false }), /launcherBridgeChooser: unknown option "nativ"/);
});

test('config.json is optional, may start with a byte order mark, and one that can\'t be read is said so', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-launcher-'));
  try {
    const file = path.join(dir, 'config.json'), logs = [], read = text => { fs.writeFileSync(file, text); return readConfig(file, l => logs.push(l)); };
    assert.deepEqual(readConfig(file, l => logs.push(l)), {});
    assert.deepEqual(read('{ "native": false }'), { native: false });
    assert.deepEqual(read('\uFEFF{ "native": false }'), { native: false });
    assert.deepEqual(read(fs.readFileSync(path.join(__dirname, '..', 'helper', 'config.example.json'), 'utf8')), { native: true });
    assert.deepEqual(logs, []);
    for (const bad of ['{ "native": fal', '', 'null', '5', '"native"']) {
      assert.deepEqual(read(bad), {}, bad);
      assert.match(logs.pop(), /^config\.json can't be read, so nothing in it counts: ./, bad);
    }
    assert.deepEqual(logs, []);
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
});
