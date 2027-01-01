'use strict';
// The mouse lock, with processes that are made up here: none is started, and no mouse is kept off anything.
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { EventEmitter } = require('node:events');
const { mouseLock } = require('../mouse-lock');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DASH = path.join(ROOT, 'edge-dashboard');
const EXE = path.join(ROOT, 'edge-native', 'edge-native.exe');
const SCRIPT_ARGS = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DASH, 'mouse-lock.ps1'), '-Width', '2560', '-Height', '720'];
const SECOND = 1000;

// `k.on` is the choice in the tray, `k.exe` and `k.script` how the next launch of each goes: 'ok', 'throw' (spawn
// throws) or 'nopid' (spawn hands back a process without a pid and reports the error afterwards).
// A process that is killed ends only when the test says so (k.ends), as a real one takes a moment.
function setup({ files = [EXE], native, screen = { width: 2560, height: 720 } } = {}) {
  const k = { on: true, files, time: 0, logs: [], exe: 'ok', script: 'ok', spawned: [], timers: [], lateErrors: [], labels: [] };
  const spawn = (file, args, options) => {
    const kind = file === 'powershell.exe' ? 'script' : 'exe';
    if (k[kind] === 'throw') throw new Error(`spawn ${file} UNKNOWN`);
    const child = new EventEmitter(), ok = k[kind] === 'ok';
    Object.assign(child, { kind, file, args, options, alive: ok, kills: 0, pid: ok ? 6000 + k.spawned.length : undefined,
      stdin: new EventEmitter(), stdout: new EventEmitter(), stderr: new EventEmitter(), kill() { child.kills++; return child.alive; } });
    k.spawned.push(child);
    if (!ok) k.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    assert.ok(k.live().length <= 1, 'two mouse locks at once');
    return child;
  };
  k.live = () => k.spawned.filter(c => c.alive);
  k.lock = mouseLock({
    dir: DASH, native, screen: () => screen, exists: p => k.files.includes(p), log: (...a) => k.logs.push(a.join(' ')), now: () => k.time,
    spawn, setTimeout: (fn, ms) => { k.timers.push({ at: k.time + ms, ms, fn }); },
    wanted: () => k.on, changed: () => k.labels.push(k.lock.running() ? 'on' : 'off')
  });
  // What the tray's checkbox does (main.js).
  k.turn = on => { k.on = on; if (on) k.lock.start(); else k.lock.stop(); };
  k.ends = (child, code = 1, ms = 60 * SECOND) => { k.time += ms; child.alive = false; child.emit('exit', code); };
  k.tick = () => { k.timers.sort((x, y) => x.at - y.at); const t = k.timers.shift(); k.time = Math.max(k.time, t.at); t.fn(); };
  k.kinds = () => k.spawned.map(c => c.kind);
  return k;
}

test('start: the exe runs, its lines go to the log, and the tray hears of it', () => {
  const k = setup();
  assert.equal(k.lock.running(), false);
  k.lock.start();
  const [child] = k.spawned;
  assert.deepEqual([child.file, child.args, child.options], [EXE, ['mouselock', '--width', '2560', '--height', '720'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
  assert.equal(k.lock.running(), true);
  assert.deepEqual(k.labels, ['on']);
  child.stdout.emit('data', Buffer.from('Edge not found\n'));
  child.stdout.emit('data', Buffer.from('Edge at 2560,0 to 5120,720\r\nEdge not found\r\n'));
  child.stderr.emit('data', Buffer.from('edge-native: mouselock could not start: Access is denied. (0x80070005)\n'));
  // The first line is the one CI looks for in the installed dashboard's log (installer/smoke-test.ps1).
  assert.deepEqual(k.logs, ['Started mouse lock (pid 6000) via edge-native', 'Mouse lock: Edge not found', 'Mouse lock: Edge at 2560,0 to 5120,720', 'Mouse lock: Edge not found',
    'Mouse lock error: edge-native: mouselock could not start: Access is denied. (0x80070005)']);
  k.lock.start();
  assert.equal(k.spawned.length, 1);
});

test('start: without the exe, or with native: false, the script runs with the arguments it always had', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const k = setup(options);
    k.lock.start();
    assert.deepEqual([k.spawned[0].file, k.spawned[0].args], ['powershell.exe', SCRIPT_ARGS]);
    assert.deepEqual(k.logs, ['Started mouse lock (pid 6000) via powershell']);
  }
});

test('start: nothing runs while it is not wanted', () => {
  const k = setup();
  k.on = false;
  k.lock.start();
  k.lock.stop();
  assert.deepEqual([k.spawned, k.logs, k.timers, k.labels], [[], [], [], []]);
});

test('a mouse lock that stops by itself is started again after 3 seconds', () => {
  for (const files of [[EXE], []]) {
    const k = setup({ files });
    k.lock.start();
    k.ends(k.spawned[0], 7);
    assert.equal(k.lock.running(), false);
    assert.deepEqual(k.timers.map(t => t.ms), [3000]);
    assert.equal(k.logs.at(-1), 'Mouse lock exited (7), restarting in 3 s');
    k.tick();
    assert.equal(k.spawned.length, 2);
    assert.deepEqual(k.labels, ['on', 'off', 'on']);
  }
});

test('turning it off stops it for good', () => {
  const k = setup();
  k.lock.start();
  k.turn(false);
  const [child] = k.spawned;
  assert.equal(child.kills, 1);
  assert.equal(k.logs.at(-1), 'Mouse lock stopped');
  k.ends(child, null);
  assert.equal(k.lock.running(), false);
  assert.deepEqual(k.labels, ['on', 'off']);
  assert.deepEqual([k.spawned.length, k.timers.length, k.logs.length], [1, 0, 2]);
  k.turn(true);
  assert.equal(k.spawned.length, 2);
});

test('turning it off while a restart is due: nothing is started when the 3 seconds are over', () => {
  const k = setup();
  k.lock.start();
  k.ends(k.spawned[0]);
  k.turn(false);
  k.tick();
  assert.equal(k.spawned.length, 1);
  assert.equal(k.lock.running(), false);
  assert.ok(!k.logs.includes('Mouse lock stopped'));
});

test('turning it on while a restart is due starts it now, once', () => {
  for (const offFirst of [false, true]) {
    const k = setup();
    k.lock.start();
    k.ends(k.spawned[0]);
    if (offFirst) k.turn(false);
    k.turn(true);
    assert.equal(k.spawned.length, 2);
    k.tick();
    assert.equal(k.spawned.length, 2);
    // Also when the 3 seconds end after the second one was turned off again.
    const again = setup();
    again.lock.start();
    again.ends(again.spawned[0], 1, 200);
    again.turn(true);
    again.turn(false);
    again.ends(again.spawned[1], null, 200);
    again.turn(true);
    again.tick();
    assert.equal(again.spawned.length, 3);
  }
});

test('turning it on while the old process is still ending: the next one starts as soon as it is gone', () => {
  const k = setup();
  k.lock.start();
  k.turn(false);
  k.turn(true);
  assert.equal(k.spawned.length, 1);
  assert.equal(k.spawned[0].kills, 1);
  k.ends(k.spawned[0], null, 50);
  assert.deepEqual(k.spawned.map(c => c.alive), [false, true]);
  assert.deepEqual(k.timers, []);
  assert.deepEqual(k.labels, ['on', 'off', 'on']);
  // It was asked to stop, so it did not "exit".
  assert.deepEqual(k.logs, ['Started mouse lock (pid 6000) via edge-native', 'Mouse lock stopped', 'Started mouse lock (pid 6001) via edge-native']);
});

test('on and off again before the old process is gone: it stays off', () => {
  const k = setup();
  k.lock.start();
  k.turn(false); k.turn(true); k.turn(false);
  k.ends(k.spawned[0], null, 50);
  assert.equal(k.spawned.length, 1);
  assert.equal(k.logs.filter(l => l === 'Mouse lock stopped').length, 1);
  k.turn(true);
  assert.equal(k.spawned.length, 2);
});

test('turning it off and on however often is no failure of the exe', () => {
  for (const onAgain of ['while it ends', 'after it ended']) {
    const k = setup();
    k.lock.start();
    for (let i = 0; i < 10; i++) {
      const [child] = k.live();
      k.turn(false);
      if (onAgain === 'while it ends') k.turn(true);
      k.ends(child, null, 100);
      if (onAgain === 'after it ended') k.turn(true);
    }
    assert.deepEqual(k.kinds(), Array(11).fill('exe'), onAgain);
    assert.ok(!k.logs.some(l => /exited|times in a row/.test(l)), k.logs.join('\n'));
    // One that stops by itself still is one: three of those, and the script takes over.
    for (let i = 0; i < 3; i++) { k.ends(k.live()[0], 1, 200); k.tick(); }
    assert.equal(k.kinds().at(-1), 'script');
  }
});

test('an exe that stops three times within 10 seconds of starting is replaced by the script, which is turned off and on like the exe', () => {
  const k = setup();
  k.lock.start();
  for (let i = 0; i < 3; i++) { k.ends(k.live()[0], 1, 200); k.tick(); }
  assert.deepEqual(k.kinds(), ['exe', 'exe', 'exe', 'script']);
  assert.deepEqual(k.spawned[3].args, SCRIPT_ARGS);
  k.turn(false);
  k.turn(true);
  k.ends(k.spawned[3], null);
  assert.deepEqual(k.kinds(), ['exe', 'exe', 'exe', 'script', 'script']);
});

test('an exe that cannot be launched: the script takes over, and not when it was turned off by then', () => {
  for (const how of ['throw', 'nopid']) {
    const k = setup();
    k.exe = how;
    k.lock.start();
    if (how === 'nopid') {
      assert.equal(k.lock.running(), false);
      k.lateErrors.shift()();
    }
    assert.equal(k.lock.running(), true);
    assert.equal(k.live()[0].kind, 'script');
    assert.deepEqual(k.labels, ['on']);
  }
  const k = setup();
  k.exe = 'nopid';
  k.lock.start();
  k.turn(false);
  k.lateErrors.shift()();
  assert.deepEqual(k.live(), []);
  k.turn(true);
  assert.equal(k.live()[0].kind, 'script');
});

test('in any order of events there is one mouse lock at most, and one running or on its way exactly when it is on', () => {
  let seed = 5;
  const random = n => { seed = (seed * 1664525 + 1013904223) % 4294967296; return Math.floor(seed / 4294967296 * n); };
  let spawned = 0, off = 0;
  for (let round = 0; round < 500; round++) {
    const k = setup({ files: round % 3 ? [EXE] : [] });
    k.lock.start();
    for (let step = 0; step < 40; step++) {
      const [child] = k.live();
      switch (random(5)) {
        case 0: k.turn(!k.on); break;
        case 1: if (child) k.ends(child, 1, random(20000)); break;
        case 2: if (child && child.kills) k.ends(child, null, 50); break;
        case 3: if (k.timers.length) k.tick(); break;
        default: k.turn(k.on);
      }
      const now = k.live();
      assert.ok(now.length <= 1);
      assert.equal(k.lock.running(), now.length === 1);
      // One that runs while it is off was told to stop.
      if (!k.on) { off++; assert.ok(now.every(c => c.kills > 0)); }
      else assert.ok(now.length === 1 || k.timers.length > 0);
    }
    // When everything has come to rest.
    for (const c of k.live()) if (c.kills) k.ends(c, null, 50);
    while (k.timers.length) k.tick();
    assert.equal(k.live().filter(c => !c.kills).length, k.on ? 1 : 0);
    spawned += k.spawned.length;
  }
  assert.ok(spawned > 3000 && off > 5000, JSON.stringify({ spawned, off }));
});

test('a missing or misspelled option is refused', () => {
  const good = { dir: DASH, native: undefined, screen: () => ({}), exists: () => true, log: () => {}, spawn: () => {}, setTimeout: () => {}, wanted: () => true, changed: () => {} };
  assert.doesNotThrow(() => mouseLock(good));
  for (const name of ['wanted', 'changed', 'screen']) assert.throws(() => mouseLock({ ...good, [name]: true }), new RegExp(`mouseLock: option "${name}" must be a function`));
  const { native: _, ...withoutNative } = good;
  assert.throws(() => mouseLock(withoutNative), /mouseLockBridgeChooser: option "native" is missing/);
  assert.throws(() => mouseLock({ ...good, nativ: false }), /mouseLockBridgeChooser: unknown option "nativ"/);
});
