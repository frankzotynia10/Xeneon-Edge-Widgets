'use strict';
// Everything here runs on fakes: no process is started, no key is pressed and no file is looked at.
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { EventEmitter } = require('node:events');
const { keySender } = require('../key-sender');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DASH = path.join(ROOT, 'edge-dashboard');
const INSTALLED = path.join(ROOT, 'edge-native', 'edge-native.exe');
const BUILT = path.join(ROOT, 'edge-native', 'target', 'release', 'edge-native.exe');
const SCRIPT_ARGS = ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', path.join(DASH, 'deck-keys.ps1')];
const SECOND = 1000;

// A process's stdin as Node hands it out: it takes lines, and an 'error' nobody listens to is thrown.
function fakeStdin() {
  const stdin = new EventEmitter();
  return Object.assign(stdin, { writable: true, written: [], write(line) { stdin.written.push(line); return true; } });
}

// `k.exe` and `k.script` say how the next launch of each goes: 'ok', 'throw' (spawn throws) or 'nopid' (spawn hands
// back a process without a pid and reports the error afterwards, as Node does for a file that isn't there).
function setup({ files = [INSTALLED], native } = {}) {
  const k = { files, time: 0, logs: [], exe: 'ok', script: 'ok', spawned: [], starts: 0, lines: [], timers: [], lateErrors: [] };
  const spawn = (file, args, options) => {
    const kind = file === 'powershell.exe' ? 'script' : 'exe';
    if (k[kind] === 'throw') throw new Error(`spawn ${kind === 'exe' ? 'UNKNOWN' : 'powershell.exe ENOENT'}`);
    const child = new EventEmitter();
    Object.assign(child, { kind, file, args, options, alive: k[kind] === 'ok', pid: k[kind] === 'ok' ? 4000 + k.spawned.length : undefined,
      stdin: fakeStdin(), stdout: new EventEmitter(), stderr: new EventEmitter() });
    // What the process prints, as the bytes Node hands over.
    child.says = text => child.stdout.emit('data', Buffer.from(text, 'utf8'));
    k.spawned.push(child);
    if (!child.alive) k.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  k.sender = keySender({
    dir: DASH, native, exists: p => k.files.includes(p), log: (...a) => k.logs.push(a.join(' ')), now: () => k.time,
    spawn, setTimeout: (fn, ms) => { k.timers.push({ at: k.time + ms, ms, fn }); },
    started: () => { k.starts++; }, line: text => k.lines.push(text)
  });
  k.live = () => k.spawned.filter(c => c.alive);
  k.exit = (child, code = 1, ms = 60 * SECOND) => { k.time += ms; child.alive = false; child.emit('exit', code); };
  k.lateError = () => k.lateErrors.shift()();
  k.tick = () => { k.timers.sort((x, y) => x.at - y.at); const t = k.timers.shift(); k.time = Math.max(k.time, t.at); t.fn(); };
  // How a command ended: 'ok', or the error's message. `undefined` while it has not been answered.
  k.send = text => { const sent = { text }; k.sender.command(text).then(() => { sent.end = 'ok'; }, e => { sent.end = e.message; }); return sent; };
  return k;
}
// Lets the promises that are settled run their callbacks.
const settle = () => new Promise(resolve => setImmediate(resolve));

test('start: runs edge-native deck from the folder next to the dashboard\'s, and says so in the log', () => {
  for (const exe of [INSTALLED, BUILT]) {
    const k = setup({ files: [exe] });
    k.sender.start();
    const [child] = k.spawned;
    assert.deepEqual([child.file, child.args, child.options], [exe, ['deck'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(k.logs, ['Started deck key sender (pid 4000) via edge-native']);
    assert.equal(k.starts, 1);
    assert.deepEqual(child.stdin.written, []);
  }
});

test('start: without the exe, or with native: false, deck-keys.ps1 runs exactly as it did before', () => {
  for (const options of [{ files: [] }, { native: false }]) {
    const k = setup(options);
    k.sender.start();
    const [child] = k.spawned;
    assert.deepEqual([child.file, child.args, child.options], ['powershell.exe', SCRIPT_ARGS, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]);
    assert.deepEqual(k.logs, ['Started deck key sender (pid 4000) via powershell']);
    assert.equal(k.starts, 1);
  }
});

test('command: the line goes to the process, and "ok" resolves it', async () => {
  const k = setup();
  k.sender.start();
  const sent = k.send('K 16,65');
  assert.deepEqual(k.spawned[0].stdin.written, ['K 16,65\n']);
  await settle();
  assert.equal(sent.end, undefined);
  k.spawned[0].says('ok\n');
  await settle();
  assert.equal(sent.end, 'ok');
});

test('command: "err" rejects it with what the process said', async () => {
  const k = setup();
  k.sender.start();
  const sent = k.send('V 50'), bare = k.send('M');
  k.spawned[0].says('err Element not found. (0x80070490)\nerr\n');
  await settle();
  assert.equal(sent.end, 'Element not found. (0x80070490)');
  assert.equal(bare.end, '');
});

test('command: answers are paired with commands in the order they were sent', async () => {
  const k = setup();
  k.sender.start();
  const sent = ['K 65', 'T SGk=', 'V 150', 'M', 'B'].map(k.send);
  assert.deepEqual(k.spawned[0].stdin.written, ['K 65\n', 'T SGk=\n', 'V 150\n', 'M\n', 'B\n']);
  k.spawned[0].says('ok\nerr no\nok\n');
  await settle();
  assert.deepEqual(sent.map(s => s.end), ['ok', 'no', 'ok', undefined, undefined]);
  k.spawned[0].says('err second\nok\n');
  await settle();
  assert.deepEqual(sent.map(s => s.end), ['ok', 'no', 'ok', 'second', 'ok']);
});

test('command: an answer may come in pieces, with PowerShell\'s line ends, and between other lines', async () => {
  const k = setup({ native: false });
  k.sender.start();
  const a = k.send('W notepad'), b = k.send('B');
  const [child] = k.spawned;
  child.says('fg note');
  child.says('pad 0 Notepad\r\navol notepad - 0\r\no');
  await settle();
  assert.deepEqual([a.end, b.end], [undefined, undefined]);
  child.says('k\r\nbats \r\n');
  child.says('ok\r\nvol 40 1\r\n');
  await settle();
  assert.deepEqual([a.end, b.end], ['ok', 'ok']);
  // "bats " with no device comes through trimmed, as the dashboard always read it.
  assert.deepEqual(k.lines, ['fg notepad 0 Notepad', 'avol notepad - 0', 'bats', 'vol 40 1']);
});

test('what the process reports is handed on a line at a time, in order, and is never taken for an answer', async () => {
  const k = setup();
  k.sender.start();
  const sent = k.send('B');
  k.spawned[0].says('vol - 0\nfg explorer 0 Progman\n\nbats razer:007A|80|0|Razer Naga;pulsar:1|-|0|Pulsar X2\navol okapp 10 0\n');
  await settle();
  assert.deepEqual(k.lines, ['vol - 0', 'fg explorer 0 Progman', 'bats razer:007A|80|0|Razer Naga;pulsar:1|-|0|Pulsar X2', 'avol okapp 10 0']);
  assert.equal(sent.end, undefined);
});

test('only "ok", "err" and "err <why>" are answers: a line that merely starts like one is handed on', async () => {
  const k = setup();
  k.sender.start();
  const sent = k.send('B');
  const notAnswers = ['error: x', 'errand', 'err:no', 'okay', 'ok then', 'OK', 'Err no'];
  k.spawned[0].says(notAnswers.join('\n') + '\n');
  await settle();
  assert.equal(sent.end, undefined);
  assert.deepEqual(k.lines, notAnswers);
  // The answer itself still is one, with whatever follows "err " as the reason.
  const more = [k.send('V 1'), k.send('V 2'), k.send('V 3')];
  k.spawned[0].says('ok\nerr error: x\nerr \r\nerr  two spaces\n');
  await settle();
  assert.deepEqual([sent, ...more].map(s => s.end), ['ok', 'error: x', '', ' two spaces']);
  assert.deepEqual(k.lines, notAnswers);
});

test('an answer nobody waits for is dropped', async () => {
  const k = setup();
  k.sender.start();
  assert.doesNotThrow(() => k.spawned[0].says('ok\nerr late\n'));
  const sent = k.send('M');
  await settle();
  assert.equal(sent.end, undefined);
  assert.deepEqual(k.lines, []);
});

test('what the process writes to stderr goes to the log', () => {
  const k = setup();
  k.sender.start();
  k.spawned[0].stderr.emit('data', Buffer.from('edge-native deck: the system volume can\'t be read: Element not found. (0x80070490)\r\n'));
  assert.equal(k.logs.at(-1), 'Deck keys: edge-native deck: the system volume can\'t be read: Element not found. (0x80070490)');
});

test('a key sender that stops: what it had not answered fails, and it is back after 2 seconds, knowing nothing', async () => {
  for (const files of [[INSTALLED], []]) {
    const via = files.length ? 'edge-native' : 'powershell';
    const k = setup({ files });
    k.sender.start();
    const answered = k.send('K 65'), lost = [k.send('V 10'), k.send('B')];
    k.spawned[0].says('ok\n');
    k.exit(k.spawned[0], 1);
    await settle();
    assert.equal(answered.end, 'ok');
    assert.deepEqual(lost.map(s => s.end), ['key sender stopped', 'key sender stopped']);
    assert.deepEqual(k.timers.map(t => t.ms), [2000]);
    assert.equal(k.spawned.length, 1);
    k.tick();
    assert.equal(k.spawned.length, 2);
    assert.equal(k.starts, 2);
    assert.deepEqual(k.logs, [`Started deck key sender (pid 4000) via ${via}`, 'Deck key sender stopped (1), restarting', `Started deck key sender (pid 4001) via ${via}`]);
    // The new one's answers are for commands sent to it, not for the ones that were lost.
    const next = k.send('M');
    assert.deepEqual(k.spawned[1].stdin.written, ['M\n']);
    k.spawned[1].says('ok\n');
    await settle();
    assert.equal(next.end, 'ok');
  }
});

test('what a key sender wrote before it stopped, and Node hands over after the next one started, answers nothing of the next one\'s', async () => {
  const k = setup();
  k.sender.start();
  const [first] = k.spawned;
  const lost = k.send('K 65');
  // Node may report the exit before it hands over the last of what the process wrote.
  k.exit(first, 1);
  const sent = k.send('V 50');
  const second = k.spawned[1];
  assert.deepEqual(second.stdin.written, ['V 50\n']);
  first.says('ok\n');
  await settle();
  assert.equal(lost.end, 'key sender stopped');
  assert.equal(sent.end, undefined);
  second.says('err Element not found. (0x80070490)\n');
  await settle();
  assert.equal(sent.end, 'Element not found. (0x80070490)');
  // The answers that follow are still in step with the commands.
  const next = [k.send('M'), k.send('B')];
  first.says('err late\nok\n');
  second.says('ok\n');
  await settle();
  assert.deepEqual(next.map(s => s.end), ['ok', undefined]);
  second.says('err no\n');
  await settle();
  assert.deepEqual(next.map(s => s.end), ['ok', 'no']);
});

test('what a key sender that stopped still had to report is dropped: the next one reports everything anew', () => {
  const k = setup();
  k.sender.start();
  const [first] = k.spawned;
  first.says('vol 40 0\n');
  k.exit(first, 1);
  // Before the next one is there, and after it has reported: a late line must not put the old volume back.
  first.says('vol 41 0\n');
  k.tick();
  const second = k.spawned[1];
  second.says('fg explorer 0 Progman\nvol 50 0\n');
  first.says('vol 42 0\nfg old 0 Old\nbats razer:007A|80|0|Razer Naga\n');
  second.says('bats\n');
  assert.deepEqual(k.lines, ['vol 40 0', 'fg explorer 0 Progman', 'vol 50 0', 'bats']);
});

test('a command that comes while the key sender is down starts it at once, and the 2 seconds that were overtaken start nothing', async () => {
  const k = setup();
  k.sender.start();
  k.exit(k.spawned[0], 1);
  const sent = k.send('K 65');
  assert.equal(k.spawned.length, 2);
  assert.equal(k.starts, 2);
  assert.deepEqual(k.spawned[1].stdin.written, ['K 65\n']);
  k.tick();
  assert.equal(k.spawned.length, 2);
  k.spawned[1].says('ok\n');
  await settle();
  assert.equal(sent.end, 'ok');
});

test('a command before start() starts the key sender as well', async () => {
  const k = setup();
  const sent = k.send('B');
  assert.deepEqual(k.spawned.map(c => c.stdin.written), [['B\n']]);
  k.sender.start();
  assert.equal(k.spawned.length, 1);
  k.spawned[0].says('ok\n');
  await settle();
  assert.equal(sent.end, 'ok');
});

test('an exe that cannot be launched: the script takes over, and a command in between fails instead of being written to nothing', async () => {
  const k = setup();
  k.exe = 'nopid';
  k.sender.start();
  // Node has not reported the failed launch yet.
  const early = k.send('K 65');
  await settle();
  assert.equal(early.end, 'key sender stopped');
  assert.deepEqual(k.spawned[0].stdin.written, []);
  assert.equal(k.starts, 0);
  k.lateError();
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'script']);
  assert.deepEqual(k.spawned[1].args, SCRIPT_ARGS);
  assert.equal(k.starts, 1);
  assert.match(k.logs[0], /^Deck key sender failed to launch via edge-native, using powershell instead: spawn /);
  assert.equal(k.logs[1], 'Started deck key sender (pid 4001) via powershell');
  const sent = k.send('K 65');
  assert.deepEqual(k.spawned[1].stdin.written, ['K 65\n']);
  k.spawned[1].says('ok\r\n');
  await settle();
  assert.equal(sent.end, 'ok');
  // For good: the exe is not tried again.
  k.exe = 'ok';
  k.exit(k.spawned[1]);
  k.tick();
  assert.equal(k.spawned.at(-1).kind, 'script');
});

test('an exe whose launch throws is replaced by the script before the command is written', async () => {
  const k = setup();
  k.exe = 'throw';
  const sent = k.send('K 65');
  assert.deepEqual(k.spawned.map(c => c.kind), ['script']);
  assert.deepEqual(k.spawned[0].stdin.written, ['K 65\n']);
  k.spawned[0].says('ok\n');
  await settle();
  assert.equal(sent.end, 'ok');
});

test('with neither the exe nor PowerShell to launch, a command fails and the dashboard goes on', async () => {
  const k = setup({ files: [] });
  k.script = 'throw';
  k.sender.start();
  const sent = k.send('K 65');
  await settle();
  assert.equal(sent.end, 'key sender stopped');
  assert.ok(k.logs.length >= 1 && k.logs.every(l => /^Deck key sender failed to launch via powershell, trying again in 30s: spawn /.test(l)), k.logs.join('\n'));
  k.script = 'ok';
  const next = k.send('K 65');
  assert.deepEqual(k.spawned[0].stdin.written, ['K 65\n']);
  k.spawned[0].says('ok\n');
  await settle();
  assert.equal(next.end, 'ok');
});

test('with nothing to launch, 50 commands are 50 tries: each fails, each is one line in the log, and one wait is left behind', async () => {
  for (const how of ['throw', 'nopid']) {
    const k = setup({ files: [] });
    k.script = how;
    const sent = [];
    for (let i = 0; i < 50; i++) {
      k.time += 100;
      sent.push(k.send('V ' + i));
      if (how === 'nopid') k.lateError();
    }
    await settle();
    assert.deepEqual(sent.map(s => s.end), Array(50).fill('key sender stopped'));
    assert.equal(k.logs.length, 50, how);
    assert.ok(k.logs.every(l => /^Deck key sender failed to launch via powershell, trying again in 30s: spawn /.test(l)), k.logs.join('\n'));
    assert.deepEqual(k.timers.map(t => t.ms), [30000], how);
    assert.equal(k.starts, 0);
    // That wait brings it back by itself once PowerShell can be launched.
    k.script = 'ok';
    k.tick();
    assert.equal(k.starts, 1);
    assert.match(k.logs.at(-1), /^Started deck key sender \(pid \d+\) via powershell$/);
    assert.deepEqual(k.timers, []);
  }
});

test('an exe that stops three times within 10 seconds of starting is replaced by the script, until the dashboard restarts', () => {
  const k = setup();
  k.sender.start();
  for (let i = 0; i < 3; i++) { k.exit(k.live()[0], 1, 200); k.tick(); }
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.equal(k.logs.at(-2), 'Deck key sender: edge-native stopped within 10s of starting, 3 times in a row. PowerShell (deck-keys.ps1) runs it from here on, until the dashboard restarts');
  assert.equal(k.logs.at(-1), 'Started deck key sender (pid 4003) via powershell');
  assert.equal(k.starts, 4);
  for (let i = 0; i < 5; i++) { k.exit(k.live()[0], 1, 200); k.tick(); }
  assert.deepEqual(k.spawned.slice(4).map(c => c.kind), Array(5).fill('script'));
});

test('a line written to a key sender that has just died is not thrown: the command fails when the exit is reported', async () => {
  const k = setup();
  k.sender.start();
  const [child] = k.spawned;
  const sent = k.send('K 65');
  const epipe = Object.assign(new Error('write EPIPE'), { code: 'EPIPE', syscall: 'write' });
  assert.doesNotThrow(() => child.stdin.emit('error', epipe));
  assert.doesNotThrow(() => child.stdin.emit('error', epipe));
  assert.equal(k.logs.at(-1), 'Deck key sender: a line written to it was lost: write EPIPE');
  assert.equal(k.logs.length, 2);
  await settle();
  assert.equal(sent.end, undefined);
  k.exit(child, null);
  await settle();
  assert.equal(sent.end, 'key sender stopped');
});

test('a missing or misspelled option is refused', () => {
  const good = { dir: DASH, native: undefined, exists: () => true, log: () => {}, spawn: () => {}, setTimeout: () => {}, started: () => {}, line: () => {} };
  assert.doesNotThrow(() => keySender(good));
  for (const name of ['started', 'line']) {
    const { [name]: _, ...rest } = good;
    assert.throws(() => keySender(rest), new RegExp(`keySender: option "${name}" must be a function`));
  }
  const { native: _, ...withoutNative } = good;
  assert.throws(() => keySender(withoutNative), /deckBridgeChooser: option "native" is missing/);
  assert.throws(() => keySender({ ...good, nativ: false }), /deckBridgeChooser: unknown option "nativ"/);
});
