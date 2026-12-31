'use strict';
// Everything here runs on fakes: no process is started and no file is looked at.
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { findNative, mediaBridgeChooser } = require('../native');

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
