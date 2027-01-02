'use strict';
// Everything here runs on fakes: no process is started and no file is looked at.
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { EventEmitter } = require('node:events');
const { findNative, mediaBridgeChooser, mediaBridge, audioBridgeChooser, audioBridge, deckBridgeChooser, deckBridge,
  mouseLockBridgeChooser, mouseLockBridge, launcherBridgeChooser, launcherBridge, sleepCoverBridgeChooser, sleepCoverBridge,
  teamsBridgeChooser, teamsBridge, dropFailedWrites } = require('../native');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DIR = path.join(ROOT, 'apple-music-edge', 'helper');
const INSTALLED = path.join(ROOT, 'edge-native', 'edge-native.exe');
const BUILT = path.join(ROOT, 'edge-native', 'target', 'release', 'edge-native.exe');
const APPLE = 'AppleMusic|iTunes|apple-music-rust';
const scriptArgs = appMatch => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, 'smtc.ps1'), '-AppMatch', appMatch];
const exeArgs = appMatch => ['smtc', '--app-match', appMatch];
const SECOND = 1000;

// `t.time` is the clock, in ms. `t.files` and `t.stopping` can be changed while a test runs.
function setup({ files = [INSTALLED], native, appMatch = APPLE, ...more } = {}) {
  const t = { files, stopping: false, time: 0, logs: [] };
  t.chooser = mediaBridgeChooser({
    dir: DIR, native, appMatch, exists: p => t.files.includes(p), log: (...a) => t.logs.push(a.join(' ')),
    stopping: () => t.stopping, now: () => t.time, ...more
  });
  // Starts the bridge, lets it run for `ms`, and has it exit with `code`. Returns what ran and the wait before the next start.
  t.run = (ms, code = 1) => {
    const run = t.chooser.next();
    t.time += ms;
    const wait = t.chooser.exited(run, code);
    if (wait !== null) t.time += wait;
    return { via: run.via, wait };
  };
  t.runs = (ms, times) => Array.from({ length: times }, () => t.run(ms).via);
  return t;
}
const plan = run => [run.via, run.file, run.args];

test('findNative: the installed exe goes before a built one, and without either there is none', () => {
  assert.equal(findNative(DIR, p => [BUILT, INSTALLED].includes(p)), INSTALLED);
  assert.equal(findNative(DIR, p => p === BUILT), BUILT);
  assert.equal(findNative(DIR, () => false), null);
  // Every helper's folder is two levels below the root, so they all find the same exe.
  assert.equal(findNative(path.join(ROOT, 'discord-edge', 'helper'), p => p === INSTALLED), INSTALLED);
});

test('with the exe there, it runs the bridge with smtc and the names to look for', () => {
  const t = setup();
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', INSTALLED, exeArgs(APPLE)]);
  assert.deepEqual(t.logs, []);
});

test('a built exe is used when none is installed', () => {
  const t = setup({ files: [BUILT] });
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', BUILT, exeArgs(APPLE)]);
});

test('native: true, or left out, uses the exe', () => {
  for (const native of [true, undefined]) assert.equal(setup({ native }).chooser.next().via, 'edge-native');
});

test('rule 1: native: false always uses the script, exactly as before', () => {
  const t = setup({ files: [INSTALLED, BUILT], native: false });
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', scriptArgs(APPLE)]);
  assert.deepEqual(t.runs(60 * SECOND, 5), Array(5).fill('powershell'));
  assert.ok(!t.logs.some(l => /edge-native|appMatch/.test(l)), t.logs.join('\n'));
});

test('rule 2: an appMatch that is not a plain list of names always uses the script, logged once', () => {
  for (const appMatch of ['Apple.*Music', '^iTunes$', 'AppleMusic|', '|iTunes', 'a||b', 'Music(Win)?', 'Zune\\.Music', 'i[Tt]unes', 'Apple+', 'a.b', 'Müsic', 'a\tb', '', ['AppleMusic'], 7, null]) {
    const t = setup({ appMatch });
    assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', scriptArgs(appMatch)], String(appMatch));
    assert.deepEqual(t.runs(60 * SECOND, 4), Array(4).fill('powershell'), String(appMatch));
    assert.equal(t.logs.filter(l => l.includes('is not a plain list of names')).length, 1, String(appMatch));
    assert.ok(t.logs[0].includes(JSON.stringify(appMatch)), t.logs[0]);
  }
});

test('rule 2: plain names go to the exe as they are', () => {
  for (const appMatch of ['AppleMusic|iTunes|apple-music-rust', 'edge', 'My Player|foo_bar-2', 'a', 'A1 b_2-c|X']) {
    const t = setup({ appMatch });
    assert.deepEqual(plan(t.chooser.next()), ['edge-native', INSTALLED, exeArgs(appMatch)]);
    assert.deepEqual(t.logs, []);
  }
});

test('rule 2: the appMatch is not looked at when native: false already rules the exe out', () => {
  const t = setup({ native: false, appMatch: 'Apple.*Music' });
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', scriptArgs('Apple.*Music')]);
  assert.deepEqual(t.logs, []);
});

test('rule 3: without the exe, the script runs as before', () => {
  const t = setup({ files: [] });
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', scriptArgs(APPLE)]);
  assert.deepEqual(t.logs, []);
});

test('rule 3: the exe is looked for at every start, so one that appears later is picked up', () => {
  const t = setup({ files: [] });
  assert.equal(t.run(60 * SECOND).via, 'powershell');
  t.files = [BUILT];
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', BUILT, exeArgs(APPLE)]);
});

test('rule 4: an exe that fails to launch hands over to the script right away', () => {
  const t = setup();
  const exe = t.chooser.next();
  const instead = t.chooser.launchFailed(exe, new Error('spawn UNKNOWN'));
  // A run to start now, not a wait.
  assert.deepEqual(plan(instead), ['powershell', 'powershell.exe', scriptArgs(APPLE)]);
  assert.deepEqual(t.logs, ['Media bridge failed to launch via edge-native, using powershell instead: spawn UNKNOWN']);
});

test('rule 4: after a failed launch the exe is never tried again', () => {
  const t = setup();
  const instead = t.chooser.launchFailed(t.chooser.next(), new Error('spawn EFTYPE'));
  t.time += 3600 * SECOND;
  assert.equal(t.chooser.exited(instead, 1), 3000);
  assert.deepEqual(t.runs(3600 * SECOND, 5), Array(5).fill('powershell'));
  assert.deepEqual(t.runs(1 * SECOND, 5), Array(5).fill('powershell'));
});

test('rule 4: a script that fails to launch is logged and tried again after 30 seconds', () => {
  const t = setup({ files: [] });
  // A wait, not a run: there is nothing else to start in its place.
  assert.strictEqual(t.chooser.launchFailed(t.chooser.next(), new Error('spawn powershell.exe ENOENT')), 30000);
  assert.deepEqual(t.logs, ['Media bridge failed to launch via powershell, trying again in 30s: spawn powershell.exe ENOENT']);
  // Also the script that took over from an exe that failed to launch.
  const both = setup();
  const instead = both.chooser.launchFailed(both.chooser.next(), new Error('spawn UNKNOWN'));
  assert.strictEqual(both.chooser.launchFailed(instead, new Error('spawn powershell.exe ENOENT')), 30000);
  assert.equal(both.logs[1], 'Media bridge failed to launch via powershell, trying again in 30s: spawn powershell.exe ENOENT');
  assert.equal(both.logs.length, 2);
});

test('rule 4: a script that keeps failing to launch is tried every 30 seconds, forever, with one line per try', () => {
  for (const files of [[], [INSTALLED]]) {
    const t = setup({ files, native: files.length ? undefined : false });
    if (files.length) t.chooser.launchFailed(t.chooser.next(), new Error('spawn UNKNOWN'));   // the exe is out
    t.logs.length = 0;
    for (let i = 0; i < 500; i++) {
      const run = t.chooser.next();
      assert.deepEqual(plan(run), ['powershell', 'powershell.exe', scriptArgs(APPLE)]);
      assert.strictEqual(t.chooser.launchFailed(run, new Error('spawn powershell.exe ENOENT')), 30000);
      t.time += 30000;
    }
    assert.equal(t.logs.length, 500);
    assert.ok(t.logs.every(l => l === 'Media bridge failed to launch via powershell, trying again in 30s: spawn powershell.exe ENOENT'));
    // Once it launches again it is the usual bridge, restarted after 3 seconds.
    assert.deepEqual(t.run(60 * SECOND), { via: 'powershell', wait: 3000 });
  }
});

test('rule 4: after a script that failed to launch, an exe that has appeared is picked up', () => {
  const t = setup({ files: [] });
  assert.strictEqual(t.chooser.launchFailed(t.chooser.next(), new Error('spawn powershell.exe ENOENT')), 30000);
  t.files = [INSTALLED];
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', INSTALLED, exeArgs(APPLE)]);
});

test('rule 7: a script that fails to launch while the helper is stopping is not tried again', () => {
  const t = setup({ files: [] });
  const run = t.chooser.next();
  t.stopping = true;
  assert.strictEqual(t.chooser.launchFailed(run, new Error('spawn powershell.exe ENOENT')), null);
  assert.deepEqual(t.logs, ['Media bridge failed to launch via powershell: spawn powershell.exe ENOENT']);
});

test('rule 5: an exe that exits is restarted after 3 seconds, with any exit code', () => {
  for (const code of [0, 1, 2, 3221225477, null]) {
    const t = setup();
    assert.deepEqual(t.run(60 * SECOND, code), { via: 'edge-native', wait: 3000 });
    assert.deepEqual(t.logs, [`Media bridge exited (code ${code}), restarting in 3s`]);
    assert.equal(t.chooser.next().via, 'edge-native');
  }
});

test('rule 5: three exe runs in a row of less than 10 seconds each hand over to the script', () => {
  const t = setup();
  assert.deepEqual(t.runs(9999, 3), ['edge-native', 'edge-native', 'edge-native']);
  assert.equal(t.logs.length, 4);
  assert.match(t.logs[3], /edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(smtc\.ps1\) runs it from here on/);
  // The third exit is still followed by the usual 3 second wait, and then it's the script.
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', scriptArgs(APPLE)]);
});

test('rule 5: after three short runs the exe is never tried again', () => {
  const t = setup();
  t.runs(100, 3);
  assert.deepEqual(t.runs(3600 * SECOND, 5), Array(5).fill('powershell'));
  assert.deepEqual(t.runs(100, 5), Array(5).fill('powershell'));
  assert.equal(t.logs.filter(l => l.includes('times in a row')).length, 1);
});

test('rule 5: a run of 10 seconds or more resets the count', () => {
  const t = setup();
  assert.deepEqual(t.runs(100, 2), ['edge-native', 'edge-native']);
  assert.equal(t.run(10 * SECOND).via, 'edge-native');   // exactly 10 seconds is long enough
  assert.deepEqual(t.runs(100, 2), ['edge-native', 'edge-native']);
  assert.equal(t.run(3600 * SECOND).via, 'edge-native');
  assert.deepEqual(t.runs(100, 2), ['edge-native', 'edge-native']);
  assert.equal(t.chooser.next().via, 'edge-native');
  assert.ok(!t.logs.some(l => l.includes('times in a row')));
  // And the third short one in a row still counts.
  assert.equal(t.run(100).via, 'edge-native');
  assert.equal(t.chooser.next().via, 'powershell');
});

test('rule 5: a script exit never counts', () => {
  // No exe yet: the script stops quickly, many times over.
  const t = setup({ files: [] });
  assert.deepEqual(t.runs(100, 10), Array(10).fill('powershell'));
  t.files = [INSTALLED];
  // The exe still gets its full three tries.
  assert.deepEqual(t.runs(100, 3), ['edge-native', 'edge-native', 'edge-native']);
  assert.equal(t.chooser.next().via, 'powershell');
});

test('rule 5: a short script run between exe runs neither counts nor resets the count', () => {
  const t = setup();
  assert.deepEqual(t.runs(100, 2), ['edge-native', 'edge-native']);
  t.files = [];
  assert.deepEqual(t.runs(100, 4), Array(4).fill('powershell'));
  assert.ok(!t.logs.some(l => l.includes('times in a row')));
  t.files = [INSTALLED];
  assert.equal(t.run(100).via, 'edge-native');
  assert.equal(t.chooser.next().via, 'powershell');
});

test('rule 6: the script is restarted after 3 seconds, forever', () => {
  const t = setup({ files: [] });
  for (let i = 0; i < 50; i++) assert.deepEqual(t.run(i % 2 ? 100 : 60 * SECOND, i % 3), { via: 'powershell', wait: 3000 });
  assert.equal(t.logs.length, 50);
  assert.ok(t.logs.every(l => /^Media bridge exited \(code [012]\), restarting in 3s$/.test(l)));
});

test('rule 7: nothing is restarted while the helper is stopping', () => {
  for (const files of [[INSTALLED], []]) {
    const t = setup({ files });
    const run = t.chooser.next();
    t.stopping = true;
    assert.equal(t.chooser.exited(run, 1), null);
    assert.equal(t.chooser.next(), null);
    assert.deepEqual(t.logs, []);
  }
});

test('rule 7: an exe that fails to launch while the helper is stopping is not replaced by the script', () => {
  const t = setup();
  const run = t.chooser.next();
  t.stopping = true;
  assert.equal(t.chooser.launchFailed(run, new Error('spawn UNKNOWN')), null);
  assert.deepEqual(t.logs, ['Media bridge failed to launch via edge-native: spawn UNKNOWN']);
});

test('rule 7: a restart that was already waiting when the helper began to stop starts nothing', () => {
  const t = setup();
  assert.equal(t.chooser.exited(t.chooser.next(), 1), 3000);
  t.stopping = true;   // during the 3 second wait
  assert.equal(t.chooser.next(), null);
});

// index.js hands the options in by name. These two keep a slip there from quietly meaning "always use the exe".
test('a misspelled option is refused', () => {
  for (const [right, wrong] of [['native', 'nativ'], ['native', 'Native'], ['appMatch', 'appmatch'], ['stopping', 'stoping']]) {
    const options = { dir: DIR, native: false, appMatch: APPLE, exists: () => true, log() {}, stopping: () => false };
    const { [right]: value, ...rest } = options;
    assert.throws(() => mediaBridgeChooser({ ...rest, [wrong]: value }), new RegExp(`unknown option "${wrong}"`));
    assert.throws(() => mediaBridgeChooser({ ...options, [wrong]: value }), new RegExp(`unknown option "${wrong}"`));
  }
});

test('a missing option is refused', () => {
  const options = { dir: DIR, native: false, appMatch: APPLE, exists: () => true, log() {}, stopping: () => false };
  for (const name of Object.keys(options)) {
    const { [name]: _, ...rest } = options;
    assert.throws(() => mediaBridgeChooser(rest), new RegExp(`option "${name}" (is missing|must be)`), name);
  }
  // native handed in but not set in config.json is fine: that is the default, use the exe.
  assert.equal(mediaBridgeChooser({ ...options, native: undefined }).next().via, 'edge-native');
});

// ---------- mediaBridge: the running itself, on a fake spawn and a fake timer ----------

// A process's stdin as Node hands it out, as far as a bridge's runner and the helper's send() go: it says it is
// writable, and takes lines. A write that failed is reported afterwards with an 'error' event, and an 'error' that
// nobody listens to is thrown. That last part is EventEmitter's own rule, the same one Node's streams follow.
function fakeStdin() {
  const stdin = new EventEmitter();
  return Object.assign(stdin, { writable: true, written: [], write(line) { stdin.written.push(line); return true; } });
}
const epipe = () => Object.assign(new Error('write EPIPE'), { code: 'EPIPE', syscall: 'write' });

// `b.exe` and `b.script` say how the next launch of each goes: 'ok', 'throw' (spawn throws) or 'nopid' (spawn hands
// back a process without a pid and reports the error afterwards, as Node does for a file that isn't there).
function bridgeSetup({ files = [INSTALLED], native, appMatch = APPLE } = {}) {
  const b = { files, stopping: false, time: 0, logs: [], exe: 'ok', script: 'ok', spawned: [], started: [], timers: [], lateErrors: [], spawnedWhileStopping: 0 };
  const spawn = (file, args, options) => {
    if (b.stopping) b.spawnedWhileStopping++;
    const kind = file === 'powershell.exe' ? 'script' : 'exe';
    if (b[kind] === 'throw') throw new Error(`spawn ${kind === 'exe' ? 'UNKNOWN' : 'powershell.exe ENOENT'}`);
    const child = new EventEmitter();
    Object.assign(child, { kind, file, args, options, alive: b[kind] === 'ok', pid: b[kind] === 'ok' ? 1000 + b.spawned.length : undefined });
    if (!b.noStdin) child.stdin = fakeStdin();
    b.spawned.push(child);
    if (!child.alive) b.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  b.bridge = mediaBridge({
    dir: DIR, native, appMatch, exists: p => b.files.includes(p), log: (...a) => b.logs.push(a.join(' ')), stopping: () => b.stopping, now: () => b.time,
    spawn, setTimeout: (fn, ms) => { b.timers.push({ at: b.time + ms, ms, fn }); },
    started: child => { b.started.push(child); if (b.startedThrows) throw new Error('could not read its output'); }
  });
  b.live = () => b.spawned.filter(c => c.alive);
  // The bridge stops after running for `ms`.
  b.exit = (child, code = 1, ms = 60 * SECOND) => { b.time += ms; child.alive = false; child.emit('exit', code); };
  b.lateError = () => b.lateErrors.shift()();
  // Lets the earliest timer run out.
  b.tick = () => { b.timers.sort((x, y) => x.at - y.at); const t = b.timers.shift(); b.time = Math.max(b.time, t.at); t.fn(); };
  return b;
}

test('mediaBridge: starts the exe, hands the process to the helper and logs how it runs', () => {
  const b = bridgeSetup();
  assert.equal(b.bridge.child(), null);
  b.bridge.start();
  assert.equal(b.spawned.length, 1);
  const [child] = b.spawned;
  assert.deepEqual([child.file, child.args, child.options], [INSTALLED, exeArgs(APPLE), { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
  assert.strictEqual(b.bridge.child(), child);
  assert.deepEqual(b.started, [child]);
  assert.deepEqual(b.logs, ['Started media bridge (pid 1000) via edge-native']);
  assert.deepEqual(b.timers, []);
});

test('mediaBridge: without the exe it starts the script, exactly as before', () => {
  const b = bridgeSetup({ files: [] });
  b.bridge.start();
  const [child] = b.spawned;
  assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', scriptArgs(APPLE), { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
  assert.deepEqual(b.logs, ['Started media bridge (pid 1000) via powershell']);
});

test('mediaBridge: a bridge that exits is started again after 3 seconds, and not before', () => {
  const b = bridgeSetup();
  b.bridge.start();
  b.exit(b.spawned[0], 1);
  assert.equal(b.bridge.child(), null);
  assert.equal(b.spawned.length, 1);
  assert.deepEqual(b.timers.map(t => t.ms), [3000]);
  b.tick();
  assert.equal(b.spawned.length, 2);
  assert.strictEqual(b.bridge.child(), b.spawned[1]);
  assert.deepEqual(b.started, b.spawned);
  assert.deepEqual(b.logs, ['Started media bridge (pid 1000) via edge-native', 'Media bridge exited (code 1), restarting in 3s', 'Started media bridge (pid 1001) via edge-native']);
  assert.deepEqual(b.timers, []);
});

test('mediaBridge: an exe that fails to launch is replaced by the script right away, whichever way it fails', () => {
  for (const how of ['throw', 'nopid']) {
    const b = bridgeSetup();
    b.exe = how;
    b.bridge.start();
    if (how === 'nopid') {
      // Node reports it a moment later. Until then nothing else is started.
      assert.equal(b.spawned.length, 1);
      assert.deepEqual(b.logs, []);
      b.lateError();
    }
    const script = b.spawned.at(-1);
    assert.equal(script.file, 'powershell.exe');
    assert.strictEqual(b.bridge.child(), script);
    // Only a process that started is handed to the helper.
    assert.deepEqual(b.started, [script]);
    assert.equal(b.logs.length, 2, how);
    assert.match(b.logs[0], /^Media bridge failed to launch via edge-native, using powershell instead: spawn /);
    assert.match(b.logs[1], /^Started media bridge \(pid \d+\) via powershell$/);
    assert.deepEqual(b.timers, []);
    // And the exe is not tried again.
    b.exe = 'ok';
    b.exit(script);
    b.tick();
    assert.equal(b.spawned.at(-1).file, 'powershell.exe');
  }
});

test('mediaBridge: a script that fails to launch is tried again every 30 seconds until it starts', () => {
  for (const how of ['throw', 'nopid']) for (const files of [[], [INSTALLED]]) {
    const b = bridgeSetup({ files });
    b.exe = 'throw';
    b.script = how;
    b.bridge.start();
    const tries = () => b.logs.filter(l => /^Media bridge failed to launch via powershell, trying again in 30s: spawn /.test(l)).length;
    for (let i = 1; i <= 200; i++) {
      if (how === 'nopid') b.lateError();
      assert.equal(b.bridge.child(), null);
      // One line per try, and one wait: two lines a minute.
      assert.equal(tries(), i);
      assert.deepEqual(b.timers.map(t => t.ms), [30000], `${how} try ${i}`);
      assert.equal(b.time, (i - 1) * 30000);
      if (i < 200) b.tick();
    }
    assert.deepEqual(b.started, []);
    // Nothing else was logged, but for the exe's own failed launch at the start.
    assert.equal(b.logs.length, 200 + files.length, b.logs.slice(0, 3).join('\n'));
    // PowerShell is back.
    b.script = 'ok';
    b.tick();
    assert.strictEqual(b.bridge.child(), b.spawned.at(-1));
    assert.match(b.logs.at(-1), /^Started media bridge \(pid \d+\) via powershell$/);
    assert.deepEqual(b.timers, []);
    assert.equal(b.live().length, 1);
  }
});

test('mediaBridge: an error from a bridge that is running is logged and changes nothing', () => {
  const b = bridgeSetup();
  b.bridge.start();
  const [child] = b.spawned;
  child.emit('error', new Error('kill EPERM'));
  assert.strictEqual(b.bridge.child(), child);
  assert.deepEqual(b.timers, []);
  assert.equal(b.logs.at(-1), 'Media bridge error: kill EPERM');
  b.exit(child);
  assert.deepEqual(b.timers.map(t => t.ms), [3000]);
});

test('mediaBridge: a bridge is restarted even when the helper failed on the process it was handed', () => {
  const b = bridgeSetup();
  b.startedThrows = true;
  assert.throws(() => b.bridge.start(), /could not read its output/);
  const [child] = b.spawned;
  assert.strictEqual(b.bridge.child(), child);
  b.startedThrows = false;
  b.exit(child);
  assert.deepEqual(b.timers.map(t => t.ms), [3000]);
  b.tick();
  assert.strictEqual(b.bridge.child(), b.spawned[1]);
  assert.equal(b.live().length, 1);
});

test('mediaBridge: a process that reports its end more than once is restarted once', () => {
  const b = bridgeSetup();
  b.bridge.start();
  const [child] = b.spawned;
  b.exit(child);
  child.emit('exit', 1);
  child.emit('error', new Error('late'));
  assert.equal(b.timers.length, 1);
  b.tick();
  assert.equal(b.spawned.length, 2);
  // The same for one that never started.
  const n = bridgeSetup();
  n.exe = 'nopid';
  n.bridge.start();
  const [failed] = n.spawned;
  n.lateError();
  failed.emit('error', new Error('again'));
  failed.emit('exit', -4058);
  assert.equal(n.spawned.length, 2);
  assert.deepEqual(n.timers, []);
  assert.strictEqual(n.bridge.child(), n.spawned[1]);
});

test('mediaBridge: nothing is started while the helper is stopping', () => {
  // The bridge exits because the helper stops it.
  const b = bridgeSetup();
  b.bridge.start();
  b.stopping = true;
  b.exit(b.spawned[0], null);
  assert.deepEqual(b.timers, []);
  assert.equal(b.bridge.child(), null);
  assert.deepEqual(b.logs, ['Started media bridge (pid 1000) via edge-native']);
  b.bridge.start();
  assert.equal(b.spawned.length, 1);
  // A restart that was already waiting.
  const w = bridgeSetup();
  w.bridge.start();
  w.exit(w.spawned[0]);
  w.stopping = true;
  w.tick();
  assert.equal(w.spawned.length, 1);
  assert.deepEqual(w.timers, []);
  // A launch that fails after the helper began to stop, for the exe and for the script.
  for (const files of [[INSTALLED], []]) {
    const f = bridgeSetup({ files });
    f.exe = f.script = 'nopid';
    f.bridge.start();
    f.stopping = true;
    f.lateError();
    assert.equal(f.spawned.length, 1);
    assert.deepEqual(f.timers, []);
    assert.equal(f.bridge.child(), null);
    assert.equal(f.spawnedWhileStopping, 0);
  }
});

test('mediaBridge: a misspelled or missing option is refused', () => {
  const options = { dir: DIR, native: undefined, appMatch: APPLE, exists: () => true, log() {}, stopping: () => false, spawn() {}, setTimeout() {}, started() {} };
  assert.doesNotThrow(() => mediaBridge(options));
  for (const name of ['spawn', 'setTimeout', 'started']) {
    const { [name]: value, ...rest } = options;
    assert.throws(() => mediaBridge(rest), new RegExp(`option "${name}" must be a function`));
    assert.throws(() => mediaBridge({ ...rest, [name + 'x']: value }), /unknown option|must be a function/);
  }
  const { native: _, ...withoutNative } = options;
  assert.throws(() => mediaBridge(withoutNative), /option "native" is missing/);
  assert.throws(() => mediaBridge({ ...options, nativ: false }), /unknown option "nativ"/);
});

// Exits, launch failures of both kinds, timers, an exe that comes and goes and the helper stopping, in 20,000 random
// orders. The seed is fixed, so a failure can be run again.
test('mediaBridge: in any order of events there is one bridge at most, and one running or on its way unless stopping', () => {
  let seed = 0;
  const random = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
  const pick = list => list[Math.floor(random() * list.length) % list.length];
  let spawned = 0, viaScript = 0, relaunchWaits = 0, stopped = 0;
  for (let n = 0; n < 20000; n++) {
    seed = n + 1;
    const b = bridgeSetup({ files: random() < 0.85 ? [INSTALLED] : [] });
    b.exe = pick(['ok', 'ok', 'ok', 'throw', 'nopid']);
    b.script = random() < 0.15 ? pick(['throw', 'nopid']) : 'ok';
    const check = after => {
      const where = `run ${n}, after ${after}\n  ${b.logs.slice(-4).join('\n  ')}`;
      const live = b.live();
      assert.ok(live.length <= 1, `${live.length} bridges are running at once: ${where}`);
      // No orphan: a bridge that runs is the one commands go to and the one that gets stopped.
      if (live.length) assert.strictEqual(b.bridge.child(), live[0], `the running bridge is not the current one: ${where}`);
      const current = b.bridge.child();
      if (current && current.pid !== undefined) assert.ok(current.alive, `the current bridge is one that ended: ${where}`);
      assert.equal(b.spawnedWhileStopping, 0, `something was started while stopping: ${where}`);
      if (!b.stopping) assert.ok(live.length + b.timers.length + b.lateErrors.length === 1, `${live.length} running, ${b.timers.length} restarts waiting, ${b.lateErrors.length} launches not reported yet: ${where}`);
      else assert.ok(live.length + b.timers.length + b.lateErrors.length <= 1, `more than one thing left while stopping: ${where}`);
    };
    b.bridge.start();
    check('start');
    for (let step = 0; step < 60; step++) {
      const r = random();
      if (b.lateErrors.length && r < 0.6) { b.lateError(); check('a launch error'); continue; }
      if (r < 0.04 && !b.stopping) { b.stopping = true; stopped++; check('stop'); continue; }
      if (r < 0.09) { b.files = b.files.length ? [] : [INSTALLED]; continue; }
      if (r < 0.13) { b.exe = pick(['ok', 'throw', 'nopid']); continue; }
      if (r < 0.17) { b.script = pick(['ok', 'ok', 'throw', 'nopid']); continue; }
      const [child] = b.live();
      if (child && r < 0.6) {
        if (random() < 0.2) child.emit('error', new Error('kill EPERM'));
        b.exit(child, pick([0, 1, null]), random() < 0.5 ? 200 : 20000);
        if (random() < 0.2) child.emit('exit', 1);
        if (random() < 0.2) child.emit('error', new Error('late'));
        check('an exit');
        continue;
      }
      if (b.timers.length) { b.tick(); check('a timer'); }
    }
    spawned += b.spawned.length;
    viaScript += b.spawned.filter(c => c.kind === 'script').length;
    relaunchWaits += b.logs.filter(l => l.includes('trying again in 30s')).length;
  }
  // The runs did get to every corner.
  assert.ok(spawned > 100000 && viaScript > 20000 && relaunchWaits > 2000 && stopped > 5000, JSON.stringify({ spawned, viaScript, relaunchWaits, stopped }));
});

// ---------- the audio bridge: the same chooser and the same running, with its own script, arguments and lines ----------

const PLAYERS = 'AppleMusic|AMPLibraryAgent|iTunes|apple-music-rust|AppleMusic|iTunes|apple-music-rust';   // what index.js makes of the default appMatch
const audioScriptArgs = (bands, processMatch) => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, 'audio.ps1'), '-Bands', String(bands), '-ProcessMatch', processMatch];
const audioExeArgs = (bands, processMatch) => ['audio', '--bands', String(bands), '--process-match', processMatch];

function audioSetup({ files = [INSTALLED], native, bands = 48, processMatch = PLAYERS } = {}) {
  const t = { files, stopping: false, time: 0, logs: [] };
  t.chooser = audioBridgeChooser({
    dir: DIR, native, bands, processMatch, exists: p => t.files.includes(p), log: (...a) => t.logs.push(a.join(' ')),
    stopping: () => t.stopping, now: () => t.time
  });
  t.run = (ms, code = 1) => {
    const run = t.chooser.next();
    t.time += ms;
    const wait = t.chooser.exited(run, code);
    if (wait !== null) t.time += wait;
    return { via: run.via, wait };
  };
  t.runs = (ms, times) => Array.from({ length: times }, () => t.run(ms).via);
  return t;
}

test('audio: with the exe there, it runs the bridge with audio, the bars and the names to look for', () => {
  const t = audioSetup();
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', INSTALLED, ['audio', '--bands', '48', '--process-match', PLAYERS]]);
  assert.deepEqual(plan(audioSetup({ files: [BUILT], bands: 24, processMatch: 'My Player|foo_bar-2' }).chooser.next()), ['edge-native', BUILT, audioExeArgs(24, 'My Player|foo_bar-2')]);
  for (const bands of [1, 256]) assert.deepEqual(plan(audioSetup({ bands }).chooser.next()), ['edge-native', INSTALLED, audioExeArgs(bands, PLAYERS)]);
  for (const native of [true, undefined]) assert.equal(audioSetup({ native }).chooser.next().via, 'edge-native');
  assert.deepEqual(t.logs, []);
});

test('audio rule 1: native: false always uses the script, exactly as before', () => {
  const t = audioSetup({ files: [INSTALLED, BUILT], native: false });
  // What index.js ran before there was an exe: audio.ps1 -Bands 48 -ProcessMatch <names>.
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe',
    ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DIR, 'audio.ps1'), '-Bands', '48', '-ProcessMatch', PLAYERS]]);
  assert.deepEqual(t.runs(60 * SECOND, 5), Array(5).fill('powershell'));
  assert.ok(!t.logs.some(l => /edge-native|processMatch|bands/.test(l)), t.logs.join('\n'));
});

test('audio rule 2: a processMatch that is not a plain list of names always uses the script, logged once', () => {
  for (const processMatch of ['AppleMusic|AMPLibraryAgent|iTunes|apple-music-rust|Apple.*Music', '^iTunes$', 'AppleMusic|', 'a||b', 'Music(Win)?', '', ['AppleMusic'], null]) {
    const t = audioSetup({ processMatch });
    assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', audioScriptArgs(48, processMatch)], String(processMatch));
    assert.deepEqual(t.runs(60 * SECOND, 4), Array(4).fill('powershell'), String(processMatch));
    assert.deepEqual(t.logs.filter(l => !l.includes('exited')), [`Audio bridge: processMatch ${JSON.stringify(processMatch)} is not a plain list of names, so PowerShell (audio.ps1) runs it instead of edge-native`]);
  }
});

test('audio rule 2: a bar count the exe does not take always uses the script, logged once', () => {
  for (const bands of [0, 257, 500, -1, 12.5, '48', NaN, null]) {
    const t = audioSetup({ bands });
    assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', audioScriptArgs(bands, PLAYERS)], String(bands));
    assert.deepEqual(t.runs(60 * SECOND, 4), Array(4).fill('powershell'), String(bands));
    assert.deepEqual(t.logs.filter(l => !l.includes('exited')), [`Audio bridge: bands ${JSON.stringify(bands)} is not a whole number from 1 to 256, so PowerShell (audio.ps1) runs it instead of edge-native`]);
  }
  // Neither is looked at when native: false already rules the exe out.
  const off = audioSetup({ native: false, bands: 500, processMatch: 'Apple.*Music' });
  assert.deepEqual(plan(off.chooser.next()), ['powershell', 'powershell.exe', audioScriptArgs(500, 'Apple.*Music')]);
  assert.deepEqual(off.logs, []);
});

test('audio rule 3: without the exe the script runs, and an exe that appears later is picked up', () => {
  const t = audioSetup({ files: [] });
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', audioScriptArgs(48, PLAYERS)]);
  assert.deepEqual(t.logs, []);
  assert.equal(t.run(60 * SECOND).via, 'powershell');
  t.files = [BUILT];
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', BUILT, audioExeArgs(48, PLAYERS)]);
});

test('audio rule 4: an exe that fails to launch hands over to the script right away, for good', () => {
  const t = audioSetup();
  const instead = t.chooser.launchFailed(t.chooser.next(), new Error('spawn UNKNOWN'));
  assert.deepEqual(plan(instead), ['powershell', 'powershell.exe', audioScriptArgs(48, PLAYERS)]);
  assert.deepEqual(t.logs, ['Audio bridge failed to launch via edge-native, using powershell instead: spawn UNKNOWN']);
  t.time += 3600 * SECOND;
  assert.equal(t.chooser.exited(instead, 1), 3000);
  assert.deepEqual(t.runs(3600 * SECOND, 5), Array(5).fill('powershell'));
  // A script that fails to launch is tried again after 30 seconds.
  assert.strictEqual(t.chooser.launchFailed(t.chooser.next(), new Error('spawn powershell.exe ENOENT')), 30000);
  assert.equal(t.logs.at(-1), 'Audio bridge failed to launch via powershell, trying again in 30s: spawn powershell.exe ENOENT');
});

test('audio rule 5: an exit is followed by a restart after 3 seconds, and three short exe runs in a row hand over to the script', () => {
  const t = audioSetup();
  assert.deepEqual(t.run(60 * SECOND, 0), { via: 'edge-native', wait: 3000 });
  assert.deepEqual(t.logs, ['Audio bridge exited (code 0), restarting in 3s']);
  assert.deepEqual(t.runs(9999, 3), ['edge-native', 'edge-native', 'edge-native']);
  assert.equal(t.logs.at(-1), 'Audio bridge: edge-native stopped within 10s of starting, 3 times in a row. PowerShell (audio.ps1) runs it from here on, until the helper restarts');
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', audioScriptArgs(48, PLAYERS)]);
  assert.deepEqual(t.runs(3600 * SECOND, 5), Array(5).fill('powershell'));
  assert.equal(t.logs.filter(l => l.includes('times in a row')).length, 1);
  // A run of 10 seconds or more in between resets the count.
  const r = audioSetup();
  r.runs(100, 2);
  assert.equal(r.run(10 * SECOND).via, 'edge-native');
  assert.deepEqual(r.runs(100, 2), ['edge-native', 'edge-native']);
  assert.equal(r.chooser.next().via, 'edge-native');
});

test('audio rule 7: nothing is restarted while the helper is stopping', () => {
  for (const files of [[INSTALLED], []]) {
    const t = audioSetup({ files });
    const run = t.chooser.next();
    t.stopping = true;
    assert.equal(t.chooser.exited(run, 1), null);
    assert.equal(t.chooser.launchFailed(run, new Error('spawn UNKNOWN')), null);
    assert.equal(t.chooser.next(), null);
    assert.deepEqual(t.logs, [`Audio bridge failed to launch via ${run.via}: spawn UNKNOWN`]);
  }
});

test('the two bridges do not share their state: one that lost the exe leaves it to the other', () => {
  const media = setup(), audio = audioSetup();
  audio.runs(100, 3);
  assert.equal(audio.chooser.next().via, 'powershell');
  assert.equal(media.chooser.next().via, 'edge-native');
  const both = { media: setup(), audio: audioSetup() };
  both.media.chooser.launchFailed(both.media.chooser.next(), new Error('spawn UNKNOWN'));
  assert.equal(both.media.chooser.next().via, 'powershell');
  assert.equal(both.audio.chooser.next().via, 'edge-native');
});

test('audio: a misspelled or missing option is refused, and so is the other bridge\'s', () => {
  const options = { dir: DIR, native: false, bands: 48, processMatch: PLAYERS, exists: () => true, log() {}, stopping: () => false };
  assert.doesNotThrow(() => audioBridgeChooser(options));
  for (const name of Object.keys(options)) {
    const { [name]: _, ...rest } = options;
    assert.throws(() => audioBridgeChooser(rest), new RegExp(`audioBridgeChooser: option "${name}" (is missing|must be)`), name);
  }
  for (const wrong of ['nativ', 'Bands', 'bars', 'processmatch', 'appMatch']) assert.throws(() => audioBridgeChooser({ ...options, [wrong]: 1 }), new RegExp(`audioBridgeChooser: unknown option "${wrong}"`));
  // And the media bridge does not take the audio bridge's.
  const media = { dir: DIR, native: false, appMatch: APPLE, exists: () => true, log() {}, stopping: () => false };
  for (const wrong of ['bands', 'processMatch']) assert.throws(() => mediaBridgeChooser({ ...media, [wrong]: 1 }), new RegExp(`mediaBridgeChooser: unknown option "${wrong}"`));
  const running = { ...options, native: undefined, spawn() {}, setTimeout() {}, started() {} };
  assert.doesNotThrow(() => audioBridge(running));
  for (const name of ['spawn', 'setTimeout', 'started']) {
    const { [name]: _, ...rest } = running;
    assert.throws(() => audioBridge(rest), new RegExp(`audioBridge: option "${name}" must be a function`));
  }
  const { native: _, ...withoutNative } = running;
  assert.throws(() => audioBridge(withoutNative), /audioBridgeChooser: option "native" is missing/);
});

// As bridgeSetup above, for the audio bridge.
function audioBridgeSetup({ files = [INSTALLED], native, bands = 48, processMatch = PLAYERS } = {}) {
  const b = { files, stopping: false, time: 0, logs: [], exe: 'ok', script: 'ok', spawned: [], started: [], timers: [], lateErrors: [], spawnedWhileStopping: 0 };
  const spawn = (file, args, options) => {
    if (b.stopping) b.spawnedWhileStopping++;
    const kind = file === 'powershell.exe' ? 'script' : 'exe';
    if (b[kind] === 'throw') throw new Error(`spawn ${kind === 'exe' ? 'UNKNOWN' : 'powershell.exe ENOENT'}`);
    const child = new EventEmitter();
    Object.assign(child, { kind, file, args, options, alive: b[kind] === 'ok', pid: b[kind] === 'ok' ? 2000 + b.spawned.length : undefined });
    if (!b.noStdin) child.stdin = fakeStdin();
    b.spawned.push(child);
    if (!child.alive) b.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  b.bridge = audioBridge({
    dir: DIR, native, bands, processMatch, exists: p => b.files.includes(p), log: (...a) => b.logs.push(a.join(' ')), stopping: () => b.stopping, now: () => b.time,
    spawn, setTimeout: (fn, ms) => { b.timers.push({ at: b.time + ms, ms, fn }); },
    started: child => { b.started.push(child); }
  });
  b.live = () => b.spawned.filter(c => c.alive);
  b.exit = (child, code = 1, ms = 60 * SECOND) => { b.time += ms; child.alive = false; child.emit('exit', code); };
  b.lateError = () => b.lateErrors.shift()();
  b.tick = () => { b.timers.sort((x, y) => x.at - y.at); const t = b.timers.shift(); b.time = Math.max(b.time, t.at); t.fn(); };
  return b;
}

test('audioBridge: starts the exe, hands the process to the helper and logs how it runs', () => {
  const b = audioBridgeSetup();
  assert.equal(b.bridge.child(), null);
  b.bridge.start();
  const [child] = b.spawned;
  assert.deepEqual([child.file, child.args, child.options], [INSTALLED, audioExeArgs(48, PLAYERS), { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
  assert.strictEqual(b.bridge.child(), child);
  assert.deepEqual(b.started, [child]);
  // The line CI looks for in the installed helper's log (installer/smoke-test.ps1).
  assert.deepEqual(b.logs, ['Started audio bridge (pid 2000) via edge-native']);
  assert.match(b.logs[0], /Started audio bridge \(pid \d+\) via edge-native/);
  assert.deepEqual(b.timers, []);
});

test('audioBridge: without the exe, or with native: false, it starts the script exactly as before', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const b = audioBridgeSetup(options);
    b.bridge.start();
    const [child] = b.spawned;
    assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', audioScriptArgs(48, PLAYERS), { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(b.logs, ['Started audio bridge (pid 2000) via powershell']);
  }
});

test('audioBridge: a bridge that exits is started again after 3 seconds, and an error from a running one changes nothing', () => {
  const b = audioBridgeSetup();
  b.bridge.start();
  b.spawned[0].emit('error', new Error('kill EPERM'));
  assert.strictEqual(b.bridge.child(), b.spawned[0]);
  b.exit(b.spawned[0], 0);
  assert.equal(b.bridge.child(), null);
  assert.deepEqual(b.timers.map(t => t.ms), [3000]);
  b.tick();
  assert.strictEqual(b.bridge.child(), b.spawned[1]);
  assert.deepEqual(b.started, b.spawned);
  assert.deepEqual(b.logs, ['Started audio bridge (pid 2000) via edge-native', 'Audio bridge error: kill EPERM', 'Audio bridge exited (code 0), restarting in 3s', 'Started audio bridge (pid 2001) via edge-native']);
});

test('audioBridge: an exe that fails to launch is replaced by the script right away, whichever way it fails', () => {
  for (const how of ['throw', 'nopid']) {
    const b = audioBridgeSetup();
    b.exe = how;
    b.bridge.start();
    if (how === 'nopid') b.lateError();
    const script = b.spawned.at(-1);
    assert.deepEqual([script.file, script.args], ['powershell.exe', audioScriptArgs(48, PLAYERS)]);
    assert.strictEqual(b.bridge.child(), script);
    assert.deepEqual(b.started, [script]);
    assert.equal(b.logs.length, 2, how);
    assert.match(b.logs[0], /^Audio bridge failed to launch via edge-native, using powershell instead: spawn /);
    assert.match(b.logs[1], /^Started audio bridge \(pid \d+\) via powershell$/);
    b.exe = 'ok';
    b.exit(script);
    b.tick();
    assert.equal(b.spawned.at(-1).file, 'powershell.exe');
  }
});

test('audioBridge: an exe that stops three times within 10 seconds is replaced by the script', () => {
  const b = audioBridgeSetup();
  b.bridge.start();
  for (let i = 0; i < 3; i++) { b.exit(b.bridge.child(), 1, 200); b.tick(); }
  assert.deepEqual(b.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.match(b.logs.at(-2), /^Audio bridge: edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(audio\.ps1\) runs it from here on/);
  assert.equal(b.logs.at(-1), 'Started audio bridge (pid 2003) via powershell');
});

// The same check as for the media bridge, in 4,000 random orders.
test('audioBridge: in any order of events there is one bridge at most, and one running or on its way unless stopping', () => {
  let seed = 0;
  const random = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
  const pick = list => list[Math.floor(random() * list.length) % list.length];
  let spawned = 0, viaScript = 0, stopped = 0;
  for (let n = 0; n < 4000; n++) {
    seed = n + 1;
    const b = audioBridgeSetup({ files: random() < 0.85 ? [INSTALLED] : [] });
    b.exe = pick(['ok', 'ok', 'ok', 'throw', 'nopid']);
    b.script = random() < 0.15 ? pick(['throw', 'nopid']) : 'ok';
    const check = after => {
      const where = `run ${n}, after ${after}\n  ${b.logs.slice(-4).join('\n  ')}`;
      const live = b.live();
      assert.ok(live.length <= 1, `${live.length} bridges are running at once: ${where}`);
      if (live.length) assert.strictEqual(b.bridge.child(), live[0], `the running bridge is not the current one: ${where}`);
      assert.equal(b.spawnedWhileStopping, 0, `something was started while stopping: ${where}`);
      if (!b.stopping) assert.ok(live.length + b.timers.length + b.lateErrors.length === 1, `${live.length} running, ${b.timers.length} restarts waiting, ${b.lateErrors.length} launches not reported yet: ${where}`);
      else assert.ok(live.length + b.timers.length + b.lateErrors.length <= 1, `more than one thing left while stopping: ${where}`);
    };
    b.bridge.start();
    check('start');
    for (let step = 0; step < 60; step++) {
      const r = random();
      if (b.lateErrors.length && r < 0.6) { b.lateError(); check('a launch error'); continue; }
      if (r < 0.04 && !b.stopping) { b.stopping = true; stopped++; check('stop'); continue; }
      if (r < 0.09) { b.files = b.files.length ? [] : [INSTALLED]; continue; }
      if (r < 0.13) { b.exe = pick(['ok', 'throw', 'nopid']); continue; }
      if (r < 0.17) { b.script = pick(['ok', 'ok', 'throw', 'nopid']); continue; }
      const [child] = b.live();
      if (child && r < 0.6) { b.exit(child, pick([0, 1, null]), random() < 0.5 ? 200 : 20000); check('an exit'); continue; }
      if (b.timers.length) { b.tick(); check('a timer'); }
    }
    spawned += b.spawned.length;
    viaScript += b.spawned.filter(c => c.kind === 'script').length;
  }
  assert.ok(spawned > 20000 && viaScript > 4000 && stopped > 1000, JSON.stringify({ spawned, viaScript, stopped }));
});

// ---------- a line written to a bridge that has just died ----------
// Between the process dying and Node's 'exit' event, stdin still says it is writable. A line the helper writes then
// fails, and Node reports that on stdin. With nobody listening there, that ended the whole helper.

test('the fake stdin throws an error nobody listens to, as Node does', () => {
  const stdin = fakeStdin();
  assert.throws(() => stdin.emit('error', epipe()), /write EPIPE/);
});

test('dropFailedWrites: a failed write is not thrown, and only the first of a process is told', () => {
  const child = { stdin: fakeStdin() }, told = [];
  dropFailedWrites(child, e => told.push(e.message));
  assert.deepEqual(told, []);
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  assert.doesNotThrow(() => child.stdin.emit('error', new Error('write EOF')));
  assert.deepEqual(told, ['write EPIPE']);
  // Each process has its own count.
  const next = { stdin: fakeStdin() };
  dropFailedWrites(next, e => told.push(e.message));
  next.stdin.emit('error', new Error('write EOF'));
  assert.deepEqual(told, ['write EPIPE', 'write EOF']);
  // Nothing else about stdin changes: it is written to as before.
  child.stdin.write('toggle\n');
  assert.deepEqual(child.stdin.written, ['toggle\n']);
});

test('dropFailedWrites: a process without a stdin is left alone', () => {
  for (const child of [{}, { stdin: null }, { stdin: undefined }]) assert.doesNotThrow(() => dropFailedWrites(child, () => assert.fail('nothing was written')));
});

// The same for both bridges: only the name in the log differs.
for (const [runner, Title, name, setupOf, pid] of [['mediaBridge', 'Media bridge', 'media bridge', bridgeSetup, 1000], ['audioBridge', 'Audio bridge', 'audio bridge', audioBridgeSetup, 2000],
  ['launcherBridge', 'App launcher bridge', 'app launcher bridge', launcherBridgeSetup, 3000], ['teamsBridge', 'Teams bridge', 'Teams bridge', teamsBridgeSetup, 4000]]) {
  const lost = `${Title}: a line written to it was lost: write EPIPE`;

  test(`${runner}: a line written to a bridge that has just died is lost, logged once, and the bridge is started again as before`, () => {
    for (const files of [[INSTALLED], []]) {   // the exe, and the script
      const via = files.length ? 'edge-native' : 'powershell';
      const b = setupOf({ files });
      b.bridge.start();
      const [child] = b.spawned;
      // The process is gone but Node has not said so yet. The helper's send() sees a writable stdin and writes.
      assert.equal(child.stdin.writable, true);
      child.stdin.write('vis off\n');
      child.stdin.write('vis off\n');
      // Node reports each failed write on stdin. Neither may be thrown.
      assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
      assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
      // One line in the log, and nothing else has happened yet: that is for the exit to do.
      assert.deepEqual(b.logs, [`Started ${name} (pid ${pid}) via ${via}`, lost]);
      assert.strictEqual(b.bridge.child(), child);
      assert.deepEqual(b.timers, []);
      assert.equal(b.spawned.length, 1);
      // The exit: restarted after 3 seconds, exactly as without the failed write.
      b.exit(child, null);
      assert.equal(b.bridge.child(), null);
      assert.deepEqual(b.timers.map(t => t.ms), [3000]);
      b.tick();
      assert.equal(b.spawned.length, 2);
      assert.strictEqual(b.bridge.child(), b.spawned[1]);
      assert.deepEqual(b.started, b.spawned);
      assert.deepEqual(b.logs, [`Started ${name} (pid ${pid}) via ${via}`, lost, `${Title} exited (code null), restarting in 3s`, `Started ${name} (pid ${pid + 1}) via ${via}`]);
      assert.deepEqual(b.timers, []);
      assert.equal(b.live().length, 1);
      // The new process is listened to as well, and gets its own line.
      assert.doesNotThrow(() => b.spawned[1].stdin.emit('error', epipe()));
      assert.equal(b.logs.at(-1), lost);
      assert.equal(b.logs.length, 5);
    }
  });

  test(`${runner}: a failed write that is reported after the exit, or while stopping, is not thrown either and starts nothing`, () => {
    const b = setupOf();
    b.bridge.start();
    const [child] = b.spawned;
    child.stdin.write('vis off\n');
    b.exit(child, 1);
    assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
    // One restart, from the exit.
    assert.deepEqual(b.timers.map(t => t.ms), [3000]);
    b.tick();
    assert.equal(b.spawned.length, 2);
    assert.equal(b.live().length, 1);
    // The helper stops: its last line to the bridge fails. Not thrown, and nothing is started.
    b.stopping = true;
    const last = b.spawned[1];
    assert.doesNotThrow(() => last.stdin.emit('error', epipe()));
    b.exit(last, null);
    assert.deepEqual(b.timers, []);
    assert.equal(b.spawned.length, 2);
    assert.equal(b.spawnedWhileStopping, 0);
  });

  test(`${runner}: a process that never started is listened to as well, and one without a stdin is started all the same`, () => {
    // Node hands back a process without a pid, with a stdin, and reports the failed launch afterwards.
    const b = setupOf();
    b.exe = 'nopid';
    b.bridge.start();
    const [failed] = b.spawned;
    assert.doesNotThrow(() => failed.stdin.emit('error', epipe()));
    b.lateError();
    // The script took over, as before.
    assert.equal(b.spawned.at(-1).file, 'powershell.exe');
    assert.strictEqual(b.bridge.child(), b.spawned.at(-1));
    assert.equal(b.live().length, 1);
    // No stdin at all: nothing to listen to, and the bridge runs and is restarted as before.
    const n = setupOf();
    n.noStdin = true;
    n.bridge.start();
    assert.equal(n.spawned[0].stdin, undefined);
    assert.deepEqual(n.logs, [`Started ${name} (pid ${pid}) via edge-native`]);
    n.exit(n.spawned[0]);
    n.tick();
    assert.strictEqual(n.bridge.child(), n.spawned[1]);
  });
}

test('a failed write changes nothing about what is started, in 2,000 random orders of events', () => {
  // The same events twice: once as they are, once with failed writes reported on stdin in between. Both must start
  // the same things in the same order and log the same lines, apart from the lines about lost writes.
  let seed = 0;
  const random = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
  const play = (n, withFailedWrites) => {
    seed = n + 1;
    const b = audioBridgeSetup({ files: random() < 0.85 ? [INSTALLED] : [] });
    let failedWrites = 0;
    b.bridge.start();
    for (let step = 0; step < 40; step++) {
      const r = random(), again = random();
      if (again < 0.5 && withFailedWrites) for (const child of b.spawned.slice(-2)) { failedWrites++; assert.doesNotThrow(() => child.stdin.emit('error', epipe())); }
      if (b.lateErrors.length && r < 0.6) { b.lateError(); continue; }
      if (r < 0.03 && !b.stopping) { b.stopping = true; continue; }
      if (r < 0.10) { b.exe = ['ok', 'throw', 'nopid'][step % 3]; continue; }
      const [child] = b.live();
      if (child && r < 0.6) { b.exit(child, 1, again < 0.5 ? 200 : 20000); continue; }
      if (b.timers.length) b.tick();
    }
    return { spawned: b.spawned.map(c => [c.file, c.args, c.pid]), logs: b.logs.filter(l => !/a line written to it was lost/.test(l)), lost: b.logs.length, timers: b.timers.map(t => t.ms), failedWrites };
  };
  let failedWrites = 0, spawned = 0;
  for (let n = 0; n < 2000; n++) {
    const plain = play(n, false), withFailed = play(n, true);
    assert.deepEqual(withFailed.spawned, plain.spawned, `run ${n}`);
    assert.deepEqual(withFailed.logs, plain.logs, `run ${n}`);
    assert.deepEqual(withFailed.timers, plain.timers, `run ${n}`);
    // At most one line about lost writes for each process.
    assert.ok(withFailed.lost - withFailed.logs.length <= withFailed.spawned.length, `run ${n}`);
    failedWrites += withFailed.failedWrites;
    spawned += plain.spawned.length;
  }
  assert.ok(failedWrites > 20000 && spawned > 5000, JSON.stringify({ failedWrites, spawned }));
});

// ---------- the Deck's key sender ----------
// The same chooser and the same runner, for the dashboard: its folder is one below the root, the script is started
// as the dashboard always started it, and a key sender that stopped is back after 2 seconds with the dashboard's own line.

const DASH = path.join(ROOT, 'edge-dashboard');
const deckScriptArgs = ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', path.join(DASH, 'deck-keys.ps1')];

function deckSetup({ files = [INSTALLED], native, ...more } = {}) {
  const t = { files, stopping: false, time: 0, logs: [] };
  t.chooser = deckBridgeChooser({ dir: DASH, native, exists: p => t.files.includes(p), log: (...a) => t.logs.push(a.join(' ')), stopping: () => t.stopping, now: () => t.time, ...more });
  t.run = (ms, code = 1) => {
    const run = t.chooser.next();
    t.time += ms;
    const wait = t.chooser.exited(run, code);
    if (wait !== null) t.time += wait;
    return { via: run.via, wait };
  };
  t.runs = (ms, times) => Array.from({ length: times }, () => t.run(ms).via);
  return t;
}

test('findNative: from the dashboard\'s folder, one below the root, it finds the same exe as the helpers do', () => {
  assert.equal(findNative(DASH, p => [BUILT, INSTALLED].includes(p), ['..']), INSTALLED);
  assert.equal(findNative(DASH, p => p === BUILT, ['..']), BUILT);
  assert.equal(findNative(DASH, () => false, ['..']), null);
  // Without being told, it looks two folders up, as for a helper: that is not where the dashboard's exe is.
  assert.equal(findNative(DASH, p => [BUILT, INSTALLED].includes(p)), null);
});

test('deck: with the exe there, installed or built, it runs edge-native deck', () => {
  assert.deepEqual(plan(deckSetup().chooser.next()), ['edge-native', INSTALLED, ['deck']]);
  assert.deepEqual(plan(deckSetup({ files: [BUILT] }).chooser.next()), ['edge-native', BUILT, ['deck']]);
  for (const native of [true, undefined]) assert.equal(deckSetup({ native }).chooser.next().via, 'edge-native');
  // An exe where a helper's would be, were the dashboard's folder a helper's, is not the one.
  assert.equal(deckSetup({ files: [path.join(ROOT, '..', 'edge-native', 'edge-native.exe')] }).chooser.next().via, 'powershell');
});

test('deck rule 1: native: false always uses the script, started exactly as the dashboard started it before', () => {
  const t = deckSetup({ native: false });
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', deckScriptArgs]);
  assert.deepEqual(t.runs(60 * SECOND, 5), Array(5).fill('powershell'));
  assert.ok(t.logs.every(l => l === 'Deck key sender stopped (1), restarting'), t.logs.join('\n'));
});

test('deck rule 3: without the exe the script runs, and an exe that appears later is picked up', () => {
  const t = deckSetup({ files: [] });
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', deckScriptArgs]);
  assert.deepEqual(t.logs, []);
  t.files = [BUILT];
  assert.deepEqual(plan(t.chooser.next()), ['edge-native', BUILT, ['deck']]);
});

test('deck rule 4: an exe that fails to launch hands over to the script right away, for good', () => {
  const t = deckSetup();
  const instead = t.chooser.launchFailed(t.chooser.next(), new Error('spawn UNKNOWN'));
  assert.deepEqual(plan(instead), ['powershell', 'powershell.exe', deckScriptArgs]);
  assert.deepEqual(t.logs, ['Deck key sender failed to launch via edge-native, using powershell instead: spawn UNKNOWN']);
  assert.deepEqual(t.runs(60 * SECOND, 5), Array(5).fill('powershell'));
});

test('deck rule 4: a script that fails to launch is logged and tried again after 30 seconds', () => {
  const t = deckSetup({ files: [] });
  assert.equal(t.chooser.launchFailed(t.chooser.next(), new Error('spawn powershell.exe ENOENT')), 30000);
  assert.deepEqual(t.logs, ['Deck key sender failed to launch via powershell, trying again in 30s: spawn powershell.exe ENOENT']);
});

test('deck rule 5: a key sender that stops is started again after 2 seconds, with the line the dashboard always logged', () => {
  for (const files of [[INSTALLED], []]) for (const code of [0, 1, null]) {
    const t = deckSetup({ files });
    assert.equal(t.chooser.exited(t.chooser.next(), code), 2000);
    assert.deepEqual(t.logs, [`Deck key sender stopped (${code}), restarting`]);
  }
});

test('deck rule 5: three exe runs in a row of less than 10 seconds each hand over to the script, until the dashboard restarts', () => {
  const t = deckSetup();
  assert.deepEqual(t.runs(200, 3), ['edge-native', 'edge-native', 'edge-native']);
  assert.equal(t.logs.at(-1), 'Deck key sender: edge-native stopped within 10s of starting, 3 times in a row. PowerShell (deck-keys.ps1) runs it from here on, until the dashboard restarts');
  assert.deepEqual(t.runs(60 * SECOND, 5), Array(5).fill('powershell'));
  assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', deckScriptArgs]);
  // The wait between two starts does not count as running: 7 s + 2 s + 7 s + 2 s + 7 s is three short runs.
  const slow = deckSetup();
  assert.deepEqual(slow.runs(7 * SECOND, 4), ['edge-native', 'edge-native', 'edge-native', 'powershell']);
});

test('deck rule 5: a run of 10 seconds or more resets the count, and a script run never counts', () => {
  const t = deckSetup();
  assert.deepEqual(t.runs(200, 2), ['edge-native', 'edge-native']);
  assert.equal(t.run(10 * SECOND).via, 'edge-native');
  assert.deepEqual(t.runs(200, 2), ['edge-native', 'edge-native']);
  assert.equal(t.chooser.next().via, 'edge-native');
  const s = deckSetup({ files: [] });
  assert.deepEqual(s.runs(200, 10), Array(10).fill('powershell'));
  s.files = [INSTALLED];
  assert.equal(s.chooser.next().via, 'edge-native');
});

test('deck: the helpers\' wording and timing are not the dashboard\'s, and the other way round', () => {
  const m = setup();
  assert.equal(m.chooser.exited(m.chooser.next(), 1), 3000);
  assert.deepEqual(m.logs, ['Media bridge exited (code 1), restarting in 3s']);
  m.runs(200, 2);
  assert.match(m.logs.at(-1), /runs it from here on, until the helper restarts$/);
  assert.deepEqual(m.chooser.next().args.slice(0, 5), ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File']);
});

test('deck: a misspelled or missing option is refused, and so is a bridge\'s own', () => {
  const good = { dir: DASH, native: undefined, exists: () => true, log: () => {}, stopping: () => false };
  assert.doesNotThrow(() => deckBridgeChooser(good));
  assert.throws(() => deckBridgeChooser({ ...good, nativ: false }), /deckBridgeChooser: unknown option "nativ"/);
  assert.throws(() => deckBridgeChooser({ ...good, appMatch: APPLE }), /deckBridgeChooser: unknown option "appMatch"/);
  const { native: _, ...withoutNative } = good;
  assert.throws(() => deckBridgeChooser(withoutNative), /deckBridgeChooser: option "native" is missing/);
  for (const name of ['exists', 'log', 'stopping']) assert.throws(() => deckBridgeChooser({ ...good, [name]: undefined }), new RegExp(`deckBridgeChooser: option "${name}" must be a function`));
  const running = { ...good, spawn: () => {}, setTimeout: () => {}, started: () => {} };
  assert.doesNotThrow(() => deckBridge(running));
  for (const name of ['spawn', 'setTimeout', 'started']) {
    const { [name]: gone, ...rest } = running;
    assert.throws(() => deckBridge(rest), new RegExp(`deckBridge: option "${name}" must be a function`));
  }
});

// As bridgeSetup above, for the Deck's key sender.
function deckBridgeSetup({ files = [INSTALLED], native } = {}) {
  const b = { files, stopping: false, time: 0, logs: [], exe: 'ok', script: 'ok', spawned: [], started: [], timers: [], lateErrors: [], spawnedWhileStopping: 0 };
  const spawn = (file, args, options) => {
    if (b.stopping) b.spawnedWhileStopping++;
    const kind = file === 'powershell.exe' ? 'script' : 'exe';
    if (b[kind] === 'throw') throw new Error(`spawn ${kind === 'exe' ? 'UNKNOWN' : 'powershell.exe ENOENT'}`);
    const child = new EventEmitter();
    Object.assign(child, { kind, file, args, options, alive: b[kind] === 'ok', pid: b[kind] === 'ok' ? 3000 + b.spawned.length : undefined, stdin: fakeStdin() });
    b.spawned.push(child);
    if (!child.alive) b.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  b.bridge = deckBridge({
    dir: DASH, native, exists: p => b.files.includes(p), log: (...a) => b.logs.push(a.join(' ')), stopping: () => b.stopping, now: () => b.time,
    spawn, setTimeout: (fn, ms) => { b.timers.push({ at: b.time + ms, ms, fn }); },
    started: child => { b.started.push(child); }
  });
  b.live = () => b.spawned.filter(c => c.alive);
  b.exit = (child, code = 1, ms = 60 * SECOND) => { b.time += ms; child.alive = false; child.emit('exit', code); };
  b.lateError = () => b.lateErrors.shift()();
  b.tick = () => { b.timers.sort((x, y) => x.at - y.at); const t = b.timers.shift(); b.time = Math.max(b.time, t.at); t.fn(); };
  return b;
}

test('deckBridge: starts the exe, hands the process to the dashboard and logs how it runs', () => {
  const b = deckBridgeSetup();
  b.bridge.start();
  const [child] = b.spawned;
  assert.deepEqual([child.file, child.args, child.options], [INSTALLED, ['deck'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
  assert.strictEqual(b.bridge.child(), child);
  assert.deepEqual(b.started, [child]);
  // The line CI looks for in the installed dashboard's log (installer/smoke-test.ps1).
  assert.deepEqual(b.logs, ['Started deck key sender (pid 3000) via edge-native']);
  assert.match(b.logs[0], /Started deck key sender \(pid \d+\) via edge-native/);
  assert.deepEqual(b.timers, []);
});

test('deckBridge: without the exe, or with native: false, it starts the script exactly as before', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const b = deckBridgeSetup(options);
    b.bridge.start();
    const [child] = b.spawned;
    assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', deckScriptArgs, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(b.logs, ['Started deck key sender (pid 3000) via powershell']);
  }
});

test('deckBridge: a key sender that exits is started again after 2 seconds, and not before', () => {
  const b = deckBridgeSetup();
  b.bridge.start();
  b.exit(b.spawned[0], 1);
  assert.equal(b.bridge.child(), null);
  assert.equal(b.spawned.length, 1);
  assert.deepEqual(b.timers.map(t => t.ms), [2000]);
  b.tick();
  assert.strictEqual(b.bridge.child(), b.spawned[1]);
  assert.deepEqual(b.started, b.spawned);
  assert.deepEqual(b.logs, ['Started deck key sender (pid 3000) via edge-native', 'Deck key sender stopped (1), restarting', 'Started deck key sender (pid 3001) via edge-native']);
  assert.deepEqual(b.timers, []);
});

test('deckBridge: an exe that fails to launch is replaced by the script right away, whichever way it fails', () => {
  for (const how of ['throw', 'nopid']) {
    const b = deckBridgeSetup();
    b.exe = how;
    b.bridge.start();
    if (how === 'nopid') b.lateError();
    const script = b.spawned.at(-1);
    assert.deepEqual([script.file, script.args], ['powershell.exe', deckScriptArgs]);
    assert.strictEqual(b.bridge.child(), script);
    assert.deepEqual(b.started, [script]);
    assert.equal(b.logs.length, 2, how);
    assert.match(b.logs[0], /^Deck key sender failed to launch via edge-native, using powershell instead: spawn /);
    assert.match(b.logs[1], /^Started deck key sender \(pid \d+\) via powershell$/);
    b.exe = 'ok';
    b.exit(script);
    b.tick();
    assert.equal(b.spawned.at(-1).file, 'powershell.exe');
  }
});

test('deckBridge: an exe that stops three times within 10 seconds is replaced by the script', () => {
  const b = deckBridgeSetup();
  b.bridge.start();
  for (let i = 0; i < 3; i++) { b.exit(b.bridge.child(), 1, 200); b.tick(); }
  assert.deepEqual(b.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.match(b.logs.at(-2), /^Deck key sender: edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(deck-keys\.ps1\) runs it from here on, until the dashboard restarts$/);
  assert.equal(b.logs.at(-1), 'Started deck key sender (pid 3003) via powershell');
});

test('deckBridge: a line written to a key sender that has just died is lost, logged once, and it is started again as before', () => {
  const b = deckBridgeSetup();
  b.bridge.start();
  const [child] = b.spawned;
  child.stdin.write('K 65\n');
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  assert.deepEqual(b.logs, ['Started deck key sender (pid 3000) via edge-native', 'Deck key sender: a line written to it was lost: write EPIPE']);
  b.exit(child, null);
  b.tick();
  assert.strictEqual(b.bridge.child(), b.spawned[1]);
  assert.equal(b.live().length, 1);
});

// ---------- start() called again ----------
// The dashboard calls start() before every command, so that a key pressed while the key sender is down brings it
// back at once, as it always did.

test('start() called again does nothing while the bridge runs', () => {
  for (const setupOf of [deckBridgeSetup, bridgeSetup, audioBridgeSetup]) {
    const b = setupOf();
    b.bridge.start();
    for (let i = 0; i < 5; i++) b.bridge.start();
    assert.equal(b.spawned.length, 1);
    assert.equal(b.started.length, 1);
    assert.equal(b.logs.length, 1);
    assert.deepEqual(b.timers, []);
  }
});

test('start() called again during the wait before a restart starts the bridge now, and the wait that was overtaken starts nothing', () => {
  const b = deckBridgeSetup();
  b.bridge.start();
  b.exit(b.spawned[0], 1);
  assert.deepEqual(b.timers.map(t => t.ms), [2000]);
  b.bridge.start();
  assert.equal(b.spawned.length, 2);
  assert.strictEqual(b.bridge.child(), b.spawned[1]);
  // The 2 seconds run out: one is running, so nothing more is started.
  b.tick();
  assert.equal(b.spawned.length, 2);
  assert.equal(b.live().length, 1);
  assert.deepEqual(b.timers, []);
});

test('a wait that was overtaken starts nothing even when the bridge has stopped again by the time it ends', () => {
  const b = deckBridgeSetup();
  b.bridge.start();
  b.exit(b.spawned[0], 1, 60 * SECOND);          // waits until 62 s
  b.time += 500;
  b.bridge.start();                               // started at 60.5 s instead
  b.exit(b.spawned[1], 1, 1000);                  // stops at 61.5 s, waits until 63.5 s
  assert.deepEqual(b.timers.map(t => t.at), [62000, 63500]);
  b.tick();                                       // 62 s: the old wait
  assert.equal(b.spawned.length, 2);
  assert.equal(b.bridge.child(), null);
  b.tick();                                       // 63.5 s: the one that counts
  assert.equal(b.spawned.length, 3);
  assert.equal(b.live().length, 1);
});

test('start() called again while a launch has not been reported yet starts nothing more', () => {
  const b = deckBridgeSetup();
  b.exe = 'nopid';
  b.bridge.start();
  b.bridge.start();
  assert.equal(b.spawned.length, 1);
  b.lateError();
  assert.deepEqual(b.spawned.map(c => c.kind), ['exe', 'script']);
  b.bridge.start();
  assert.equal(b.spawned.length, 2);
});

test('start() called again after a script that could not be launched tries it now, and the 30 seconds that were overtaken start nothing', () => {
  const b = deckBridgeSetup({ files: [] });
  b.script = 'throw';
  b.bridge.start();
  assert.deepEqual(b.timers.map(t => t.ms), [30000]);
  b.script = 'ok';
  b.bridge.start();
  assert.equal(b.live().length, 1);
  b.tick();
  assert.equal(b.live().length, 1);
  assert.equal(b.spawned.length, 1);   // the one that threw was never a process
});

test('start() called again and again while nothing can be launched: one line for each try, and one wait at most', () => {
  for (const how of ['throw', 'nopid']) for (const setupOf of [deckBridgeSetup, bridgeSetup, audioBridgeSetup]) {
    const b = setupOf({ files: [] });
    b.script = how;
    const failed = /^(Deck key sender|Media bridge|Audio bridge) failed to launch via powershell, trying again in 30s: spawn /;
    // 50 commands, a tenth of a second apart.
    for (let i = 1; i <= 50; i++) {
      b.time = i * 100;
      b.bridge.start();
      if (how === 'nopid') b.lateError();
      assert.equal(b.logs.length, i, how);
      assert.match(b.logs.at(-1), failed);
      // The one wait is the first try's, however many tries failed since.
      assert.deepEqual(b.timers.map(t => t.at), [30100], `${how}, after ${i} tries`);
    }
    // It runs out: tried again, which is one more line and the next wait.
    b.tick();
    if (how === 'nopid') b.lateError();
    assert.equal(b.logs.length, 51);
    assert.deepEqual(b.timers.map(t => t.at), [60100]);
    assert.equal(b.bridge.child(), null);
    // PowerShell is back by the time that one runs out.
    b.script = 'ok';
    b.tick();
    assert.strictEqual(b.bridge.child(), b.live()[0]);
    assert.match(b.logs.at(-1), /^Started .* via powershell$/);
    assert.deepEqual(b.timers, []);
  }
});

test('a wait after a failed launch that was overtaken by a start which worked starts nothing, and the next failed launch has a wait of its own', () => {
  const b = deckBridgeSetup({ files: [] });
  b.script = 'throw';
  b.bridge.start();                               // fails at 0 s, waits until 30 s
  b.script = 'ok';
  b.time = 5 * SECOND;
  b.bridge.start();                               // works at 5 s
  b.script = 'throw';
  b.exit(b.spawned[0], 1, 10 * SECOND);           // stops at 15 s, waits until 17 s
  b.tick();                                       // 17 s: fails to launch, and the first wait still runs
  assert.deepEqual(b.timers.map(t => t.at), [30000]);
  assert.equal(b.logs.filter(l => /failed to launch via powershell, trying again in 30s/.test(l)).length, 2);
  b.tick();                                       // 30 s: tried again, as the line at 17 s said it would be
  assert.equal(b.logs.filter(l => /failed to launch via powershell, trying again in 30s/.test(l)).length, 3);
  assert.deepEqual(b.timers.map(t => t.at), [60000]);
  // A start that works in between: the wait that is left starts nothing when it ends.
  b.script = 'ok';
  b.bridge.start();
  assert.equal(b.live().length, 1);
  b.tick();
  assert.equal(b.live().length, 1);
  assert.equal(b.spawned.length, 2);
  assert.deepEqual(b.timers, []);
});

test('start() called again does not start a bridge while the helper is stopping', () => {
  const b = bridgeSetup();
  b.bridge.start();
  b.stopping = true;
  b.exit(b.spawned[0], null);
  b.bridge.start();
  b.bridge.start();
  assert.equal(b.spawned.length, 1);
  assert.equal(b.spawnedWhileStopping, 0);
});

test('deckBridge: with start() called at any moment there is one key sender at most, and one running or on its way', () => {
  let seed = 0;
  const random = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
  const pick = list => list[Math.floor(random() * list.length) % list.length];
  let spawned = 0, viaScript = 0, again = 0, overtaken = 0;
  for (let n = 0; n < 4000; n++) {
    seed = n + 1;
    const b = deckBridgeSetup({ files: random() < 0.85 ? [INSTALLED] : [] });
    b.exe = pick(['ok', 'ok', 'ok', 'throw', 'nopid']);
    b.script = random() < 0.15 ? pick(['throw', 'nopid']) : 'ok';
    const check = after => {
      const where = `run ${n}, after ${after}\n  ${b.logs.slice(-4).join('\n  ')}`;
      const live = b.live();
      assert.ok(live.length + b.lateErrors.length <= 1, `${live.length} key senders are running and ${b.lateErrors.length} launches are not reported yet: ${where}`);
      if (live.length) assert.strictEqual(b.bridge.child(), live[0], `the running key sender is not the current one: ${where}`);
      assert.ok(live.length + b.lateErrors.length + b.timers.length >= 1, `nothing is running and nothing is on its way: ${where}`);
      assert.deepEqual(b.started, b.spawned.filter(c => c.pid !== undefined), `the dashboard was not handed every process that started, once: ${where}`);
      assert.ok(b.timers.filter(t => t.ms === 30000).length <= 1, `more than one wait after a failed launch: ${where}`);
    };
    b.bridge.start();
    check('start');
    for (let step = 0; step < 60; step++) {
      const r = random();
      if (r < 0.25) { again++; b.bridge.start(); check('start() again'); continue; }
      if (b.lateErrors.length && r < 0.6) { b.lateError(); check('a launch error'); continue; }
      if (r < 0.30) { b.files = b.files.length ? [] : [INSTALLED]; continue; }
      if (r < 0.34) { b.exe = pick(['ok', 'throw', 'nopid']); continue; }
      if (r < 0.38) { b.script = pick(['ok', 'ok', 'throw', 'nopid']); continue; }
      const [child] = b.live();
      if (child && r < 0.7) { b.exit(child, pick([0, 1, null]), random() < 0.5 ? 200 : 20000); check('an exit'); continue; }
      if (b.timers.length) {
        const before = b.spawned.length, busy = b.live().length + b.lateErrors.length;
        b.tick();
        if (busy) { overtaken++; assert.equal(b.spawned.length, before, `a wait that was overtaken started something: run ${n}`); }
        check('a timer');
      }
    }
    spawned += b.spawned.length;
    viaScript += b.spawned.filter(c => c.kind === 'script').length;
  }
  assert.ok(spawned > 20000 && viaScript > 4000 && again > 20000 && overtaken > 1000, JSON.stringify({ spawned, viaScript, again, overtaken }));
});

// ---------- the mouse lock ----------
// The dashboard's as well. What it does with it (turning it on and off) is tested in edge-dashboard/test/mouse-lock.test.js.

const EDGE = { width: 2560, height: 720 };
const lockScriptArgs = (width, height) => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(DASH, 'mouse-lock.ps1'), '-Width', String(width), '-Height', String(height)];
const lockExeArgs = (width, height) => ['mouselock', '--width', String(width), '--height', String(height)];

// `t.screen` can be changed while a test runs.
function lockSetup({ files = [INSTALLED], native, screen = EDGE } = {}) {
  const t = { files, screen, stopping: false, time: 0, logs: [] };
  t.chooser = mouseLockBridgeChooser({ dir: DASH, native, screen: () => t.screen, exists: p => t.files.includes(p), log: (...a) => t.logs.push(a.join(' ')), stopping: () => t.stopping, now: () => t.time });
  t.run = (ms, code = 1) => {
    const run = t.chooser.next();
    t.time += ms;
    const wait = t.chooser.exited(run, code);
    if (wait !== null) t.time += wait;
    return { via: run.via, wait };
  };
  t.runs = (ms, times) => Array.from({ length: times }, () => t.run(ms).via);
  return t;
}

test('mouse lock: with the exe there, installed or built, it runs edge-native mouselock with the size of the screen', () => {
  assert.deepEqual(plan(lockSetup().chooser.next()), ['edge-native', INSTALLED, lockExeArgs(2560, 720)]);
  assert.deepEqual(plan(lockSetup({ files: [BUILT], screen: { width: 1920, height: 480 } }).chooser.next()), ['edge-native', BUILT, lockExeArgs(1920, 480)]);
  for (const native of [true, undefined]) assert.equal(lockSetup({ native }).chooser.next().via, 'edge-native');
});

test('mouse lock rule 1 and 3: with native: false, or without the exe, the script gets exactly what it always got', () => {
  for (const options of [{ native: false }, { files: [] }]) {
    const t = lockSetup(options);
    assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', lockScriptArgs(2560, 720)]);
    assert.deepEqual(t.logs, []);
  }
  const later = lockSetup({ files: [] });
  assert.equal(later.chooser.next().via, 'powershell');
  later.files = [BUILT];
  assert.equal(later.chooser.next().via, 'edge-native');
});

test('mouse lock rule 2: a screen size the exe does not take goes to the script as it is, logged once', () => {
  for (const [width, height] of [[2560, 720.5], ['2560', '720'], [0, 720], [2560, -720], [65536, 720], [2560, 65536], [undefined, undefined], [2560, null], [NaN, 720], [Infinity, 720], [[2560], 720], [2560, true]]) {
    const t = lockSetup({ screen: { width, height } });
    assert.deepEqual(plan(t.chooser.next()), ['powershell', 'powershell.exe', lockScriptArgs(width, height)], `${width} ${height}`);
    assert.deepEqual(t.runs(60 * SECOND, 3), Array(3).fill('powershell'));
    assert.deepEqual(t.logs.filter(l => !/^Mouse lock exited/.test(l)),
      [`Mouse lock: screen size ${JSON.stringify(width)} x ${JSON.stringify(height)} is not two whole numbers from 1 to 65535, so PowerShell (mouse-lock.ps1) runs it instead of edge-native`]);
  }
  for (const [width, height] of [[1, 1], [65535, 65535], [2560.0, 720]]) {
    const t = lockSetup({ screen: { width, height } });
    assert.deepEqual(plan(t.chooser.next()), ['edge-native', INSTALLED, lockExeArgs(width, height)]);
    assert.deepEqual(t.logs, []);
  }
});

test('mouse lock: the size is asked for at every start, as the dashboard always did', () => {
  for (const [files, args] of [[[INSTALLED], lockExeArgs], [[], lockScriptArgs]]) {
    const t = lockSetup({ files });
    t.run(60 * SECOND);
    t.screen = { width: 1920, height: 480 };
    assert.deepEqual(t.chooser.next().args, args(1920, 480));
  }
});

test('mouse lock rules 4, 5 and 7: as for the others, with the dashboard\'s own line for an exit', () => {
  const t = lockSetup();
  assert.deepEqual(plan(t.chooser.launchFailed(t.chooser.next(), new Error('spawn UNKNOWN'))), ['powershell', 'powershell.exe', lockScriptArgs(2560, 720)]);
  assert.deepEqual(t.logs, ['Mouse lock failed to launch via edge-native, using powershell instead: spawn UNKNOWN']);
  for (const code of [0, 1, 2, null]) {
    const s = lockSetup();
    assert.deepEqual(s.run(60 * SECOND, code), { via: 'edge-native', wait: 3000 });
    assert.deepEqual(s.logs, [`Mouse lock exited (${code}), restarting in 3 s`]);
  }
  const short = lockSetup();
  assert.deepEqual(short.runs(200, 4), ['edge-native', 'edge-native', 'edge-native', 'powershell']);
  assert.equal(short.logs.at(-2), 'Mouse lock: edge-native stopped within 10s of starting, 3 times in a row. PowerShell (mouse-lock.ps1) runs it from here on, until the dashboard restarts');
  const quits = lockSetup();
  const run = quits.chooser.next();
  quits.stopping = true;
  assert.equal(quits.chooser.exited(run, null), null);
  assert.equal(quits.chooser.next(), null);
  assert.deepEqual(quits.logs, []);
});

test('mouse lock: a misspelled or missing option is refused, and so is another bridge\'s own', () => {
  const good = { dir: DASH, native: undefined, screen: () => EDGE, exists: () => true, log: () => {}, stopping: () => false };
  assert.doesNotThrow(() => mouseLockBridgeChooser(good));
  assert.throws(() => mouseLockBridgeChooser({ ...good, nativ: false }), /mouseLockBridgeChooser: unknown option "nativ"/);
  assert.throws(() => mouseLockBridgeChooser({ ...good, bands: 48 }), /mouseLockBridgeChooser: unknown option "bands"/);
  for (const name of ['native', 'screen']) {
    const { [name]: _, ...rest } = good;
    assert.throws(() => mouseLockBridgeChooser(rest), new RegExp(`mouseLockBridgeChooser: option "${name}" is missing`));
  }
  assert.throws(() => deckBridgeChooser({ ...good }), /deckBridgeChooser: unknown option "screen"/);
  assert.throws(() => mouseLockBridge({ ...good, spawn: () => {}, setTimeout: () => {} }), /mouseLockBridge: option "started" must be a function/);
});

// ---------- the App launcher's bridge ----------
// A helper's again. What the helper sends it and makes of its answers is tested in launcher-edge/test.

const LAUNCHER = path.join(ROOT, 'launcher-edge', 'helper');
const launcherScriptArgs = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(LAUNCHER, 'launcher.ps1')];

// As bridgeSetup above, for the App launcher's bridge.
function launcherBridgeSetup(options) { return helperBridgeSetup(launcherBridge, LAUNCHER, 3000, options); }

// As bridgeSetup above, for a helper's bridge that takes no options of its own. Its processes get the pids from `pid` on.
function helperBridgeSetup(runner, dir, pid, { files = [INSTALLED], native } = {}) {
  const b = { files, stopping: false, time: 0, logs: [], exe: 'ok', script: 'ok', spawned: [], started: [], timers: [], lateErrors: [], spawnedWhileStopping: 0 };
  const spawn = (file, args, options) => {
    if (b.stopping) b.spawnedWhileStopping++;
    const kind = file === 'powershell.exe' ? 'script' : 'exe';
    if (b[kind] === 'throw') throw new Error(`spawn ${file} UNKNOWN`);
    const child = new EventEmitter();
    Object.assign(child, { kind, file, args, options, alive: b[kind] === 'ok', pid: b[kind] === 'ok' ? pid + b.spawned.length : undefined });
    if (!b.noStdin) child.stdin = fakeStdin();
    b.spawned.push(child);
    if (!child.alive) b.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  b.bridge = runner({
    dir, native, exists: p => b.files.includes(p), log: (...a) => b.logs.push(a.join(' ')), stopping: () => b.stopping, now: () => b.time,
    spawn, setTimeout: (fn, ms) => { b.timers.push({ at: b.time + ms, ms, fn }); },
    started: child => { b.started.push(child); }
  });
  b.live = () => b.spawned.filter(c => c.alive);
  b.exit = (child, code = 1, ms = 60 * SECOND) => { b.time += ms; child.alive = false; child.emit('exit', code); };
  b.lateError = () => b.lateErrors.shift()();
  b.tick = () => { b.timers.sort((x, y) => x.at - y.at); const t = b.timers.shift(); b.time = Math.max(b.time, t.at); t.fn(); };
  return b;
}

test('launcherBridge: starts the exe, installed or built, hands the process to the helper and logs how it runs', () => {
  for (const [files, native] of [[[INSTALLED, BUILT], undefined], [[BUILT], true]]) {
    const b = launcherBridgeSetup({ files, native });
    b.bridge.start();
    const [child] = b.spawned;
    assert.deepEqual([child.file, child.args, child.options], [files[0], ['launcher'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.strictEqual(b.bridge.child(), child);
    assert.deepEqual(b.started, [child]);
    // The line CI looks for in the installed helper's log (installer/smoke-test.ps1).
    assert.deepEqual(b.logs, ['Started app launcher bridge (pid 3000) via edge-native']);
  }
});

test('launcherBridge: without the exe, or with native: false, it starts the script exactly as before', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const b = launcherBridgeSetup(options);
    b.bridge.start();
    const [child] = b.spawned;
    assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', launcherScriptArgs, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(b.logs, ['Started app launcher bridge (pid 3000) via powershell']);
  }
});

test('launcherBridge: an exe that appears later is picked up at the next start', () => {
  const b = launcherBridgeSetup({ files: [] });
  b.bridge.start();
  b.files = [INSTALLED];
  b.exit(b.spawned[0]);
  assert.deepEqual(b.timers.map(t => t.ms), [3000]);
  b.tick();
  assert.deepEqual(b.spawned.map(c => c.kind), ['script', 'exe']);
});

test('launcherBridge: an exe that fails to launch is replaced by the script right away, for good, whichever way it fails', () => {
  for (const how of ['throw', 'nopid']) {
    const b = launcherBridgeSetup();
    b.exe = how;
    b.bridge.start();
    if (how === 'nopid') b.lateError();
    const script = b.spawned.at(-1);
    assert.deepEqual([script.file, script.args], ['powershell.exe', launcherScriptArgs]);
    assert.deepEqual(b.started, [script]);
    assert.match(b.logs[0], /^App launcher bridge failed to launch via edge-native, using powershell instead: spawn /);
    b.exe = 'ok';
    b.exit(script);
    b.tick();
    assert.equal(b.spawned.at(-1).file, 'powershell.exe');
  }
});

test('launcherBridge: an exe that stops three times within 10 seconds is replaced by the script', () => {
  const b = launcherBridgeSetup();
  b.bridge.start();
  for (let i = 0; i < 3; i++) { b.exit(b.bridge.child(), 1, 200); b.tick(); }
  assert.deepEqual(b.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.match(b.logs.at(-2), /^App launcher bridge: edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(launcher\.ps1\) runs it from here on/);
});

test('launcherBridge: nothing is started while the helper is stopping', () => {
  const b = launcherBridgeSetup();
  b.bridge.start();
  b.stopping = true;
  b.exit(b.spawned[0], null);
  assert.deepEqual([b.spawned.length, b.timers.length, b.logs.length], [1, 0, 1]);
});

test('launcherBridge: a misspelled or missing option is refused, and so is another bridge\'s own', () => {
  const good = { dir: LAUNCHER, native: undefined, exists: () => true, log: () => {}, stopping: () => false };
  assert.doesNotThrow(() => launcherBridgeChooser(good));
  for (const wrong of ['nativ', 'appMatch', 'bands', 'screen']) assert.throws(() => launcherBridgeChooser({ ...good, [wrong]: 1 }), new RegExp(`launcherBridgeChooser: unknown option "${wrong}"`));
  const { native: _, ...withoutNative } = good;
  assert.throws(() => launcherBridgeChooser(withoutNative), /launcherBridgeChooser: option "native" is missing/);
  assert.throws(() => launcherBridge({ ...good, spawn: () => {}, setTimeout: () => {} }), /launcherBridge: option "started" must be a function/);
});

// ---------- the sleep cover ----------
// The combined helper's own. How it is run, and what the helper makes of its lines, is tested in sleep-cover.test.js.

const COMBINED = path.join(ROOT, 'edge-helper');
const sleepOptions = { dir: COMBINED, config: 'C:\\some where\\sleep.json', native: undefined, exists: p => p === INSTALLED, log: () => {}, stopping: () => false, now: () => 0 };
const sleepScriptArgs = ['-NoProfile', '-NonInteractive', '-STA', '-ExecutionPolicy', 'Bypass', '-File', path.join(COMBINED, 'sleep.ps1'), '-ConfigPath', sleepOptions.config];

test('sleepCoverBridge: the exe, installed or built, or the script, each with the path of sleep.json', () => {
  for (const file of [INSTALLED, BUILT]) {
    assert.deepEqual(sleepCoverBridgeChooser({ ...sleepOptions, exists: p => p === file }).next(), { via: 'edge-native', file, args: ['sleep', '--config', sleepOptions.config], startedAt: 0 });
  }
  for (const other of [{ native: false }, { exists: () => false }]) {
    assert.deepEqual(sleepCoverBridgeChooser({ ...sleepOptions, ...other }).next(), { via: 'powershell', file: 'powershell.exe', args: sleepScriptArgs, startedAt: 0 });
  }
});

test('sleepCoverBridge: it is started again after 5 seconds, whichever it is', () => {
  for (const native of [true, false]) {
    const logs = [], chooser = sleepCoverBridgeChooser({ ...sleepOptions, native, log: l => logs.push(l) });
    assert.equal(chooser.exited(chooser.next(), 1), 5000);
    assert.deepEqual(logs, ['Sleep cover exited (code 1), restarting in 5s']);
  }
});

test('sleepCoverBridge: a misspelled or missing option is refused, and so is another bridge\'s own', () => {
  assert.doesNotThrow(() => sleepCoverBridgeChooser(sleepOptions));
  for (const wrong of ['nativ', 'configPath', 'appMatch', 'bands', 'screen']) assert.throws(() => sleepCoverBridgeChooser({ ...sleepOptions, [wrong]: 1 }), new RegExp(`sleepCoverBridgeChooser: unknown option "${wrong}"`));
  for (const name of ['native', 'config']) {
    const { [name]: _, ...rest } = sleepOptions;
    assert.throws(() => sleepCoverBridgeChooser(rest), new RegExp(`sleepCoverBridgeChooser: option "${name}" is missing`));
  }
  assert.throws(() => sleepCoverBridge({ ...sleepOptions, spawn: () => {}, setTimeout: () => {} }), /sleepCoverBridge: option "started" must be a function/);
  for (const other of [launcherBridgeChooser, mediaBridgeChooser]) assert.throws(() => other({ ...sleepOptions, appMatch: 'a' }), /unknown option "config"/);
});

// ---------- the Teams meeting bridge ----------
// The Teams helper's. What the helper sends it and makes of its lines is tested in teams-edge/test.

const TEAMS = path.join(ROOT, 'teams-edge', 'helper');
const teamsScriptArgs = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(TEAMS, 'teams-uia.ps1')];
function teamsBridgeSetup(options) { return helperBridgeSetup(teamsBridge, TEAMS, 4000, options); }

test('teamsBridge: starts the exe, installed or built, hands the process to the helper and logs how it runs', () => {
  for (const [files, native] of [[[INSTALLED, BUILT], undefined], [[BUILT], true]]) {
    const b = teamsBridgeSetup({ files, native });
    b.bridge.start();
    const [child] = b.spawned;
    assert.deepEqual([child.file, child.args, child.options], [files[0], ['teams'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.strictEqual(b.bridge.child(), child);
    assert.deepEqual(b.started, [child]);
    // The line CI looks for in the installed helper's log (installer/smoke-test.ps1).
    assert.deepEqual(b.logs, ['Started Teams bridge (pid 4000) via edge-native']);
  }
});

test('teamsBridge: without the exe, or with native: false, it starts the script exactly as before', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const b = teamsBridgeSetup(options);
    b.bridge.start();
    const [child] = b.spawned;
    assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', teamsScriptArgs, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(b.logs, ['Started Teams bridge (pid 4000) via powershell']);
  }
});

test('teamsBridge: an exe that appears later is picked up at the next start', () => {
  const b = teamsBridgeSetup({ files: [] });
  b.bridge.start();
  b.files = [INSTALLED];
  b.exit(b.spawned[0]);
  assert.deepEqual(b.logs.at(-1), 'Teams bridge exited (code 1), restarting in 3s');
  assert.deepEqual(b.timers.map(t => t.ms), [3000]);
  b.tick();
  assert.deepEqual(b.spawned.map(c => c.kind), ['script', 'exe']);
});

test('teamsBridge: an exe that fails to launch is replaced by the script right away, for good, whichever way it fails', () => {
  for (const how of ['throw', 'nopid']) {
    const b = teamsBridgeSetup();
    b.exe = how;
    b.bridge.start();
    if (how === 'nopid') b.lateError();
    const script = b.spawned.at(-1);
    assert.deepEqual([script.file, script.args], ['powershell.exe', teamsScriptArgs]);
    assert.deepEqual(b.started, [script]);
    assert.match(b.logs[0], /^Teams bridge failed to launch via edge-native, using powershell instead: spawn /);
    b.exe = 'ok';
    b.exit(script);
    b.tick();
    assert.equal(b.spawned.at(-1).file, 'powershell.exe');
  }
});

test('teamsBridge: an exe that stops three times within 10 seconds is replaced by the script', () => {
  const b = teamsBridgeSetup();
  b.bridge.start();
  for (let i = 0; i < 3; i++) { b.exit(b.bridge.child(), 1, 200); b.tick(); }
  assert.deepEqual(b.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.match(b.logs.at(-2), /^Teams bridge: edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(teams-uia\.ps1\) runs it from here on, until the helper restarts$/);
  // An exe that ran for longer in between keeps its place.
  const c = teamsBridgeSetup();
  c.bridge.start();
  for (const ms of [200, 200, 11 * SECOND, 200, 200]) { c.exit(c.bridge.child(), 1, ms); c.tick(); }
  assert.deepEqual(c.spawned.map(x => x.kind), ['exe', 'exe', 'exe', 'exe', 'exe', 'exe']);
});

test('teamsBridge: nothing is started while the helper is stopping', () => {
  const b = teamsBridgeSetup();
  b.bridge.start();
  b.stopping = true;
  b.exit(b.spawned[0], null);
  assert.deepEqual([b.spawned.length, b.timers.length, b.logs.length], [1, 0, 1]);
});

test('teamsBridge: a misspelled or missing option is refused, and so is another bridge\'s own', () => {
  const good = { dir: TEAMS, native: undefined, exists: () => true, log: () => {}, stopping: () => false };
  assert.doesNotThrow(() => teamsBridgeChooser(good));
  for (const wrong of ['nativ', 'process', 'appMatch', 'bands', 'screen', 'config']) assert.throws(() => teamsBridgeChooser({ ...good, [wrong]: 1 }), new RegExp(`teamsBridgeChooser: unknown option "${wrong}"`));
  const { native: _, ...withoutNative } = good;
  assert.throws(() => teamsBridgeChooser(withoutNative), /teamsBridgeChooser: option "native" is missing/);
  assert.throws(() => teamsBridge({ ...good, spawn: () => {}, setTimeout: () => {} }), /teamsBridge: option "started" must be a function/);
});
