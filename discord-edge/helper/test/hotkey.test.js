'use strict';
// Everything here runs on fakes: no process is started and no key is pressed.
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { EventEmitter } = require('events');
const { pressHotkey } = require('../hotkey');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DIR = path.join(ROOT, 'discord-edge', 'helper');
const INSTALLED = path.join(ROOT, 'edge-native', 'edge-native.exe');
const BUILT = path.join(ROOT, 'edge-native', 'target', 'release', 'edge-native.exe');
const SCRIPT_ARGS = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, 'sendkeys.ps1'), '17', '18', '16', '80'];
const OPTIONS = { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] };

// A stand-in for child_process.spawn. `pids` gives each spawn's pid in turn; undefined is a child that never started.
function setup({ files = [], native, pids = [100, 101], clock = [0, 0], throws } = {}) {
  const spawned = [], logs = [];
  const spawn = (file, args, options) => {
    if (throws && !spawned.length) { spawned.push({ file, args, options }); throw new Error(throws); }
    const child = Object.assign(new EventEmitter(), { stdout: new EventEmitter(), stderr: new EventEmitter(), pid: pids[spawned.length] });
    spawned.push({ file, args, options, child });
    return child;
  };
  const deps = { dir: DIR, native, spawn, exists: p => files.includes(p), log: (...a) => logs.push(a.join(' ')), now: () => clock.shift() };
  return { spawned, logs, press: () => pressHotkey([0x11, 0x12, 0x10, 0x50], deps) };
}
const calls = spawned => spawned.map(s => [s.file, s.args]);

test('with the exe there, it is run with sendkeys and the key codes', () => {
  const t = setup({ files: [INSTALLED] });
  t.press();
  assert.deepEqual(calls(t.spawned), [[INSTALLED, ['sendkeys', '17', '18', '16', '80']]]);
  assert.deepEqual(t.spawned[0].options, OPTIONS);
});

test('the installed exe goes before a built one', () => {
  const t = setup({ files: [BUILT, INSTALLED] });
  t.press();
  assert.deepEqual(calls(t.spawned), [[INSTALLED, ['sendkeys', '17', '18', '16', '80']]]);
});

test('a built exe is used when none is installed', () => {
  const t = setup({ files: [BUILT] });
  t.press();
  assert.deepEqual(calls(t.spawned), [[BUILT, ['sendkeys', '17', '18', '16', '80']]]);
});

test('without the exe, the PowerShell script runs as before', () => {
  const t = setup();
  t.press();
  assert.deepEqual(calls(t.spawned), [['powershell.exe', SCRIPT_ARGS]]);
  assert.deepEqual(t.spawned[0].options, OPTIONS);
});

test('native: false uses the script even with the exe there', () => {
  const t = setup({ files: [INSTALLED, BUILT], native: false });
  t.press();
  assert.deepEqual(calls(t.spawned), [['powershell.exe', SCRIPT_ARGS]]);
});

test('native: true, or left out, uses the exe', () => {
  for (const native of [true, undefined]) {
    const t = setup({ files: [INSTALLED], native });
    t.press();
    assert.equal(t.spawned[0].file, INSTALLED);
  }
});

test('an exe that fails to launch falls back to the script, once', () => {
  const t = setup({ files: [INSTALLED], pids: [undefined, undefined] });
  t.press();
  t.spawned[0].child.emit('error', new Error('spawn UNKNOWN'));
  assert.deepEqual(calls(t.spawned), [[INSTALLED, ['sendkeys', '17', '18', '16', '80']], ['powershell.exe', SCRIPT_ARGS]]);
  assert.deepEqual(t.logs, ['Hotkey failed to launch via edge-native, using powershell instead: spawn UNKNOWN']);
  // Neither a second error from the exe nor a script that fails to launch too starts anything more.
  t.spawned[0].child.emit('error', new Error('again'));
  t.spawned[1].child.emit('error', new Error('spawn ENOENT'));
  assert.equal(t.spawned.length, 2);
  assert.equal(t.logs[2], 'Hotkey failed to launch via powershell: spawn ENOENT');
});

test('an exe that spawn refuses outright falls back to the script, once', () => {
  const t = setup({ files: [INSTALLED], throws: 'spawn EFTYPE' });
  t.press();
  assert.deepEqual(calls(t.spawned), [[INSTALLED, ['sendkeys', '17', '18', '16', '80']], ['powershell.exe', SCRIPT_ARGS]]);
  assert.deepEqual(t.logs, ['Hotkey failed to launch via edge-native, using powershell instead: spawn EFTYPE']);
});

test('a non-zero exit of the exe is logged and never retried', () => {
  const t = setup({ files: [INSTALLED], clock: [1000, 1085] });
  t.press();
  t.spawned[0].child.stderr.emit('data', 'edge-native: SendInput down failed for 17\n');
  t.spawned[0].child.emit('exit', 1);
  assert.equal(t.spawned.length, 1);
  assert.deepEqual(t.logs, ['Hotkey sent via edge-native (exit 1) in 85 ms: edge-native: SendInput down failed for 17']);
});

test('an error after the exe started is logged and never retried', () => {
  const t = setup({ files: [INSTALLED] });
  t.press();
  t.spawned[0].child.emit('error', new Error('kill EPERM'));
  assert.equal(t.spawned.length, 1);
  assert.deepEqual(t.logs, ['Hotkey process error via edge-native: kill EPERM']);
});

test('the log line names the path that ran and how long it took', () => {
  const exe = setup({ files: [INSTALLED], clock: [5000, 5085] });
  exe.press();
  exe.spawned[0].child.emit('exit', 0);
  assert.deepEqual(exe.logs, ['Hotkey sent via edge-native (exit 0) in 85 ms']);

  const script = setup({ clock: [5000, 5412] });
  script.press();
  script.spawned[0].child.stdout.emit('data', ' out ');
  script.spawned[0].child.stderr.emit('data', 'err\r\n');
  script.spawned[0].child.emit('exit', 0);
  assert.deepEqual(script.logs, ['Hotkey sent via powershell (exit 0) in 412 ms: out err']);
});

test('after a fallback, the time is the script\'s own', () => {
  const t = setup({ files: [INSTALLED], pids: [undefined, 101], clock: [1000, 1010, 1400] });
  t.press();
  t.spawned[0].child.emit('error', new Error('spawn UNKNOWN'));
  t.spawned[1].child.emit('exit', 0);
  assert.equal(t.logs[1], 'Hotkey sent via powershell (exit 0) in 390 ms');
});
