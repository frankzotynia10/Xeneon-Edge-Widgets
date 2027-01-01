'use strict';
// The sleep cover's process as the helper runs it, with processes and timers that are made up: nothing covers the screen.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { sleepCover, nativeIn } = require('../sleep-cover');
const { fakes, epipe } = require('./fakes');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DIR = path.join(ROOT, 'edge-helper');
const CONFIG = path.join(DIR, 'sleep.json');
const EXE = path.join(ROOT, 'edge-native', 'edge-native.exe');
const SCRIPT_ARGS = ['-NoProfile', '-NonInteractive', '-STA', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, 'sleep.ps1'), '-ConfigPath', CONFIG];
const PIPES = { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] };

function setup({ files = [EXE], native } = {}) {
  const k = Object.assign(fakes(), { logs: [] });
  k.options = { dir: DIR, config: CONFIG, native, exists: p => files.includes(p), log: (...a) => k.logs.push(a.join(' ')), now: () => k.time, spawn: k.spawn, setTimeout: k.setTimeout };
  k.cover = sleepCover(k.options);
  return k;
}
function running(options) {
  const k = setup(options);
  k.cover.start();
  return k;
}
const state = k => [k.cover.sleeping(), k.cover.running()];

test('start: the exe runs, with the path of sleep.json', () => {
  const k = setup();
  assert.deepEqual(state(k), [false, false]);
  k.cover.start();
  const [child] = k.spawned;
  assert.deepEqual([child.file, child.args, child.options], [EXE, ['sleep', '--config', CONFIG], PIPES]);
  assert.deepEqual(state(k), [false, true]);
  // The line that CI looks for in the installed helper's log (installer/smoke-test.ps1).
  assert.deepEqual(k.logs, ['Started sleep cover (pid 9000) via edge-native']);
});

test('start: without the exe, or with native: false, the script runs as it always did', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const k = running(options);
    assert.deepEqual([k.spawned[0].file, k.spawned[0].args, k.spawned[0].options], ['powershell.exe', SCRIPT_ARGS, PIPES]);
    assert.deepEqual(k.logs, ['Started sleep cover (pid 9000) via powershell']);
  }
});

test('the commands go to it as they are, a line each', () => {
  const k = setup();
  assert.equal(k.cover.send('sleep'), false);   // not started yet
  k.cover.start();
  for (const cmd of ['sleep', 'wake', 'toggle', 'reload']) assert.equal(k.cover.send(cmd), true);
  assert.equal(k.spawned[0].got, 'sleep\nwake\ntoggle\nreload\n');
});

test('whether the cover is on is what it says itself, and the log tells when that changes', async () => {
  for (const options of [{}, { files: [] }]) {
    const k = running(options), [child] = k.spawned;
    k.logs.length = 0;
    await k.says(child, 'info hotkey ctrl+alt+shift+f10', 'state awake');
    assert.equal(k.cover.sleeping(), false);
    await k.says(child, 'state sleeping');
    assert.equal(k.cover.sleeping(), true);
    await k.says(child, 'info reloaded', '', 'error Edge screen not found');
    assert.equal(k.cover.sleeping(), true);
    await k.says(child, 'state awake');
    assert.equal(k.cover.sleeping(), false);
    child.stderr.write('odd\n\n');
    await k.settle();
    assert.deepEqual(k.logs, ['sleep: info hotkey ctrl+alt+shift+f10', 'Edge cover on', 'sleep: info reloaded', 'sleep: error Edge screen not found', 'Edge cover off', 'sleep stderr: odd']);
  }
});

test('one that stops takes the cover with it, and is started again after 5 seconds', async () => {
  const k = running(), [child] = k.spawned;
  await k.says(child, 'state awake', 'state sleeping');
  assert.deepEqual(state(k), [true, true]);
  k.ends(child, 7);
  assert.deepEqual(state(k), [false, false]);
  assert.equal(k.cover.send('sleep'), false);
  assert.equal(k.logs.at(-1), 'Sleep cover exited (code 7), restarting in 5s');
  assert.deepEqual([k.spawned.length, k.timers.map(t => t.ms)], [1, [5000]]);
  // What it said last can come after its end. It doesn't count: the cover is gone.
  await k.says(child, 'state sleeping');
  assert.equal(k.cover.sleeping(), false);
  k.tick();
  assert.deepEqual([k.spawned.length, ...state(k)], [2, false, true]);
  assert.equal(k.cover.send('sleep'), true);
  assert.deepEqual([child.got, k.spawned[1].got], ['', 'sleep\n']);
  await k.says(child, 'state sleeping');
  assert.equal(k.cover.sleeping(), false);
  await k.says(k.spawned[1], 'state sleeping');
  assert.equal(k.cover.sleeping(), true);
});

test('a command written to one that has just died does not end the helper', () => {
  const k = running(), [child] = k.spawned;
  child.alive = false;
  assert.equal(k.cover.send('sleep'), true);   // Node has yet to hear of it
  k.cover.send('sleep');
  assert.doesNotThrow(() => { child.stdin.emit('error', epipe()); child.stdin.emit('error', epipe()); });
  assert.deepEqual(k.logs.slice(1), ['Sleep cover: a line written to it was lost: write EPIPE']);
  child.stdin.writable = false;
  assert.equal(k.cover.send('sleep'), false);
  k.ends(child);
  k.tick();
  assert.equal(k.spawned.length, 2);
});

test('an exe that can\'t be launched is replaced by the script right away, and nothing is sent to it', () => {
  for (const how of ['throw', 'nopid']) {
    const k = setup();
    k.exe = how;
    k.cover.start();
    if (how === 'nopid') {
      assert.deepEqual([...state(k), k.cover.send('sleep')], [false, false, false]);
      k.lateErrors.shift()();
    }
    const script = k.spawned.at(-1);
    assert.deepEqual([script.file, script.args], ['powershell.exe', SCRIPT_ARGS]);
    assert.deepEqual([...state(k), k.cover.send('sleep'), script.got], [false, true, true, 'sleep\n']);
  }
});

test('an exe that stops three times within 10 seconds of starting is replaced by the script', () => {
  const k = running();
  for (let i = 0; i < 3; i++) { k.ends(k.spawned.at(-1), 1, 200); k.tick(); }
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.match(k.logs.at(-2), /^Sleep cover: edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(sleep\.ps1\) runs it/);
});

test('stop: it is told and killed, and not started again', () => {
  const k = running(), [child] = k.spawned;
  k.cover.stop();
  assert.deepEqual([child.got, child.kills], ['quit\n', 1]);
  k.ends(child, null);
  assert.deepEqual([k.spawned.length, k.timers.length, k.logs.length], [1, 0, 1]);
});

test('stop: during the 5 seconds before a restart nothing is started any more, and without a process it is fine too', () => {
  const k = running();
  k.ends(k.spawned[0]);
  assert.doesNotThrow(k.cover.stop);
  k.tick();
  assert.equal(k.spawned.length, 1);
  assert.doesNotThrow(setup().cover.stop);
});

test('a missing or misspelled option is refused', () => {
  const { options } = setup();
  for (const name of ['native', 'config']) {
    const { [name]: _, ...rest } = options;
    assert.throws(() => sleepCover(rest), new RegExp(`sleepCoverBridgeChooser: option "${name}" is missing`));
  }
  assert.throws(() => sleepCover({ ...options, nativ: false }), /sleepCoverBridgeChooser: unknown option "nativ"/);
  assert.throws(() => sleepCover({ ...options, spawn: undefined }), /sleepCoverBridge: option "spawn" must be a function/);
});

test('"native" is found in sleep.json as the script finds the other keys: also in a file that is no good JSON', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-sleep-'));
  try {
    const file = path.join(dir, 'sleep.json'), read = text => { fs.writeFileSync(file, text); return nativeIn(file); };
    assert.equal(nativeIn(file), undefined);   // no file
    assert.equal(nativeIn(dir), undefined);    // one that can't be read
    for (const text of ['', '{}', '{ "hotkey": "", "dim": 0.5 }', '{ "native": null }', '{ "native": "false" }', '{ "nativ": false }', '{ "not native": false }']) assert.equal(read(text), undefined, text);
    assert.equal(read('{ "native": true }'), true);
    for (const text of ['{ "native": false }', '{\r\n  "dim": 0.5,\r\n  "native" : false\r\n}', '{"wallpaper":"C:\\Pictures\\night.jpg","native":false}', '{ "native": false, }']) {
      assert.equal(read(text), false, text);
      assert.equal(read('\uFEFF' + text), false, text);
      assert.equal(read(Buffer.from('\uFEFF' + text, 'utf16le')), false, text);
      assert.equal(read(Buffer.from('\uFEFF' + text, 'utf16le').swap16()), false, text);
    }
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
});
