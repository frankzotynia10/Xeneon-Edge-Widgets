'use strict';
// deck.js and its key sender, with processes that are made up here: no process is started, no key is pressed, and
// the lights are never asked for. The only files are a deck.json and a prefs.json in a folder of their own.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { EventEmitter } = require('node:events');
const { readJson, parseJsonFile } = require('../json-file');

const DASH = path.resolve(__dirname, '..');
const EXE = path.join(DASH, '..', 'edge-native', 'edge-native.exe');
const BOM = '\uFEFF';
// The folders made here are taken away again.
const folders = [];
const folder = name => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), name)); folders.push(dir); return dir; };
test.after(() => { for (const dir of folders) fs.rmSync(dir, { recursive: true, force: true }); });

// One app slider, one that follows the app in front, the system's, and a key. A second profile for one app.
const CONFIG = { grid: { cols: 5, rows: 3 }, profiles: [
  { id: 'default', name: 'Default', apps: [], pages: [{ id: 'main', name: 'Main', buttons: {
    '0,0': { title: 'Spotify', action: { type: 'volume', app: 'Spotify' } },
    '1,0': { title: 'In front', action: { type: 'volume', app: 'front' } },
    '2,0': { title: 'System', action: { type: 'volume' } },
    '3,0': { title: 'Copy', action: { type: 'keys', keys: 'Ctrl+C' } },
    '4,0': { title: 'Mouse', action: { type: 'battery' } } } }] },
  { id: 'wow', name: 'WoW', apps: ['Wow.exe'], pages: [{ id: 'main', name: 'Main', buttons: {} }] }] };

// A deck.js of its own for each test, which knows nothing of the ones before: its deck.json is CONFIG, and `prefs`
// is the text of its prefs.json (none when left out). `k.exe` says whether edge-native.exe is there.
function setup({ prefs, exe = true } = {}) {
  const dir = folder('edge-deck-');
  fs.writeFileSync(path.join(dir, 'deck.json'), JSON.stringify(CONFIG));
  const prefsFile = path.join(dir, 'prefs.json');
  if (prefs !== undefined) fs.writeFileSync(prefsFile, prefs);
  process.env.DECK_FILE = path.join(dir, 'deck.json');
  for (const id of Object.keys(require.cache)) if (id.startsWith(DASH + path.sep) && !id.startsWith(__dirname + path.sep)) delete require.cache[id];
  const deck = require('../deck');
  delete process.env.DECK_FILE;

  const k = { deck, dir, prefsFile, exe, time: 0, logs: [], spawned: [], timers: [], profiles: [], volumes: [] };
  const spawn = (file, args) => {
    const child = new EventEmitter();
    const stdin = Object.assign(new EventEmitter(), { writable: true, written: [], write(line) { stdin.written.push(line); return true; } });
    Object.assign(child, { file, args, pid: 5000 + k.spawned.length, stdin, stdout: new EventEmitter(), stderr: new EventEmitter() });
    child.says = text => child.stdout.emit('data', Buffer.from(text, 'utf8'));
    k.spawned.push(child);
    return child;
  };
  k.pc = { spawn, setTimeout: (fn, ms) => { k.timers.push({ at: k.time + ms, ms, fn }); }, exists: p => k.exe && p === EXE, prefs: prefsFile };
  k.start = () => deck.startKeys({ log: (...a) => k.logs.push(a.join(' ')), pc: k.pc });
  k.tick = () => { k.timers.sort((x, y) => x.at - y.at); const t = k.timers.shift(); k.time = Math.max(k.time, t.at); t.fn(); };
  k.exit = (child, code = 1) => { k.time += 60000; child.emit('exit', code); };
  deck.onChange(change => k.profiles.push(change));
  deck.onVolume(volume => k.volumes.push(JSON.parse(JSON.stringify(volume))));
  return k;
}
// Lets the promises that are settled run their callbacks.
const settle = () => new Promise(resolve => setImmediate(resolve));

test('the key sender is edge-native.exe from the folder next to the dashboard\'s, or deck-keys.ps1 without it', () => {
  const k = setup();
  k.start();
  assert.deepEqual([k.spawned[0].file, k.spawned[0].args], [EXE, ['deck']]);
  assert.deepEqual(k.logs, ['Started deck key sender (pid 5000) via edge-native']);
  const without = setup({ exe: false });
  without.start();
  assert.deepEqual([without.spawned[0].file, without.spawned[0].args], ['powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', path.join(DASH, 'deck-keys.ps1')]]);
  assert.deepEqual(without.logs, ['Started deck key sender (pid 5000) via powershell']);
});

test('"native": false in prefs.json keeps the script, also in a file saved with a byte order mark', () => {
  const started = prefs => { const k = setup({ prefs }); k.start(); return [k.spawned[0].file === EXE ? 'exe' : k.spawned[0].file, k.logs.length]; };
  // No file, or one that says nothing about it, or says yes: the exe, and nothing to tell.
  for (const prefs of [undefined, '{}', '{ "mouseLock": false }', '{ "native": true }', BOM + '{ "native": true }'])
    assert.deepEqual(started(prefs), ['exe', 1], JSON.stringify(prefs));
  for (const prefs of ['{ "native": false }', '{\r\n  "mouseLock": true,\r\n  "native": false\r\n}\r\n', BOM + '{ "native": false }', BOM + '{\r\n  "native": false,\r\n  "mouseLock": true\r\n}\r\n'])
    assert.deepEqual(started(prefs), ['powershell.exe', 1], JSON.stringify(prefs));
});

test('a prefs.json that can\'t be read is said so once, and the exe runs', () => {
  for (const prefs of ['{ "native": fal', '', BOM, 'null']) {
    const k = setup({ prefs });
    k.start();
    assert.equal(k.spawned[0].file, EXE);
    assert.equal(k.logs.length, 2, JSON.stringify(prefs));
    assert.match(k.logs[0], /^Deck key sender: prefs\.json can't be read, so "native" in it counts for nothing: ./);
    assert.equal(k.logs[1], 'Started deck key sender (pid 5000) via edge-native');
  }
});

test('prefs.json is read once: the choice holds until the dashboard restarts', () => {
  const k = setup({ prefs: '{ "native": false }' });
  k.start();
  fs.writeFileSync(k.prefsFile, '{ "native": true }');
  k.exit(k.spawned[0]);
  k.tick();
  k.start();
  assert.deepEqual(k.spawned.map(c => c.file), ['powershell.exe', 'powershell.exe']);
});

test('a key sender is told which apps to watch half a second after it started, and again when the list changes', async () => {
  const k = setup();
  k.start();
  const [first] = k.spawned;
  assert.deepEqual(first.stdin.written, []);
  assert.deepEqual(k.timers.map(t => t.ms), [500]);
  k.tick();
  // The app on a slider. No app is in front yet, so the slider that follows it adds none.
  assert.deepEqual(first.stdin.written, ['W Spotify\n']);
  first.says('ok\n');
  first.says('fg chrome 0 Chrome_WidgetWin_1\n');
  assert.deepEqual(first.stdin.written, ['W Spotify\n', 'W Spotify,chrome\n']);
  // The same app again, or another window of it: nothing new to watch.
  first.says('ok\nfg chrome 0 Chrome_WidgetWin_1\nfg chrome 1 Chrome_WidgetWin_1\n');
  assert.equal(first.stdin.written.length, 2);
  await settle();
  assert.deepEqual(k.timers, []);
});

test('a key sender that was started again watches nothing yet, so it is told the list it never heard', async () => {
  const k = setup();
  k.start();
  k.tick();
  const [first] = k.spawned;
  first.says('ok\nfg chrome 0 Chrome_WidgetWin_1\nok\n');
  assert.deepEqual(first.stdin.written, ['W Spotify\n', 'W Spotify,chrome\n']);
  k.exit(first);
  assert.deepEqual(k.timers.map(t => t.ms), [2000]);
  k.tick();
  const second = k.spawned[1];
  assert.deepEqual(second.stdin.written, []);
  assert.deepEqual(k.timers.map(t => t.ms), [500]);
  k.tick();
  // The list is the one the first was told last, and it is sent all the same.
  assert.deepEqual(second.stdin.written, ['W Spotify,chrome\n']);
  second.says('ok\n');
  await settle();
  // A third one, after a command brought it back before its 2 seconds were up.
  k.exit(second);
  const pressed = k.deck.press('default', 'main', '3,0');
  const third = k.spawned[2];
  assert.deepEqual(third.stdin.written, ['K 17,67\n']);
  third.says('ok\n');
  await pressed;
  k.tick();   // the 500 ms of the third (the 2 seconds that were overtaken are still waiting)
  assert.deepEqual(third.stdin.written, ['K 17,67\n', 'W Spotify,chrome\n']);
  assert.equal(k.logs.filter(l => /^Started deck key sender \(pid \d+\) via edge-native$/.test(l)).length, 3);
});

test('"fg": the app in front picks the profile, and Windows\' own windows pick none', () => {
  const k = setup();
  k.start();
  const [child] = k.spawned;
  assert.deepEqual(k.deck.current().profile, 'default');
  assert.deepEqual(k.deck.foreground(), { app: '', fullscreen: false });
  child.says('fg chrome 0 Chrome_WidgetWin_1\n');
  assert.deepEqual(k.profiles, [{ profile: 'default', fg: 'chrome' }]);
  assert.deepEqual(k.deck.foreground(), { app: 'chrome', fullscreen: false });
  // Another app of the same profile changes what is in front, and tells nobody about a profile.
  child.says('fg notepad 0 Notepad\n');
  assert.equal(k.profiles.length, 1);
  assert.equal(k.deck.current().fg, 'notepad');
  // An app that has a profile, whatever its case, and fullscreen.
  child.says('fg wow 1 GxWindowClass\n');
  assert.deepEqual(k.profiles.at(-1), { profile: 'wow', fg: 'wow' });
  assert.deepEqual(k.deck.foreground(), { app: 'wow', fullscreen: true });
  assert.deepEqual([k.deck.current().profile, k.deck.current().fg], ['wow', 'wow']);
  // Alt+Tab, Task View, the taskbar and Start leave the Deck where it was.
  for (const cls of ['ForegroundStaging', 'MultitaskingViewFrame', 'XamlExplorerHostIslandWindow', 'TaskSwitcherWnd', 'Shell_TrayWnd', 'Shell_SecondaryTrayWnd', 'Windows.UI.Core.CoreWindow', 'NotifyIconOverflowWindow', 'TopLevelWindowForOverflowXamlIsland'])
    child.says(`fg explorer 0 ${cls}\n`);
  assert.deepEqual(k.deck.foreground(), { app: 'wow', fullscreen: true });
  assert.equal(k.profiles.length, 2);
  // A line that is not whole changes nothing.
  child.says('fg \nfg explorer\nfg explorer 2 Progman\nfg  0 Progman\n');
  assert.deepEqual(k.deck.foreground(), { app: 'wow', fullscreen: true });
  // A window without a class name, and one whose class name has spaces.
  child.says('fg explorer 0\n');
  assert.deepEqual(k.deck.foreground(), { app: 'explorer', fullscreen: false });
  assert.deepEqual(k.profiles.at(-1), { profile: 'default', fg: 'explorer' });
  child.says('fg ? 1 Some Class Name\n');
  assert.deepEqual(k.deck.foreground(), { app: '?', fullscreen: true });
  // The app in front is the one the slider that follows it watches. "?" is no name to watch.
  assert.deepEqual(child.stdin.written, ['W Spotify,chrome\n', 'W Spotify,notepad\n', 'W Spotify,wow\n', 'W Spotify,explorer\n', 'W Spotify\n']);
});

test('"vol" and "avol": the volumes are kept and told, with "-" for none', () => {
  const k = setup();
  k.start();
  const [child] = k.spawned;
  assert.deepEqual(k.deck.current().volume, { system: null, apps: {}, fg: '' });
  child.says('vol 40 0\n');
  assert.deepEqual(k.volumes, [{ system: { level: 40, muted: false }, apps: {}, fg: '' }]);
  child.says('vol 0 1\navol Spotify 55 0\n');
  assert.deepEqual(k.volumes.at(-1), { system: { level: 0, muted: true }, apps: { spotify: { level: 55, muted: false } }, fg: '' });
  // An app's name in any case is the same app. "-": it plays nothing now, or there is no playback device.
  child.says('avol SPOTIFY 100 1\navol chrome - 0\nvol - 0\n');
  assert.deepEqual(k.volumes.at(-1), { system: null, apps: { spotify: { level: 100, muted: true }, chrome: null }, fg: '' });
  assert.equal(k.volumes.length, 6);
  assert.deepEqual(k.deck.current().volume, k.volumes.at(-1));
});

test('"bats": the batteries go to the battery buttons, and a tap on one asks for them again', async () => {
  const k = setup();
  k.start();
  const [child] = k.spawned;
  child.says('bats razer:007A|80|0|Razer Naga;pulsar:1|-|1|Pulsar X2\n');
  assert.deepEqual(k.deck.battery.list(), [
    { id: 'razer:007A', level: 80, charging: false, name: 'Razer Naga' },
    { id: 'pulsar:1', level: null, charging: true, name: 'Pulsar X2' }]);
  // No device at all: "bats " comes through without its space.
  child.says('bats \n');
  assert.deepEqual(k.deck.battery.list(), []);
  const asked = k.deck.press('default', 'main', '4,0');
  assert.deepEqual(child.stdin.written, ['B\n']);
  child.says('ok\n');
  await asked;
});

test('a line that is none of these changes nothing, and is not an answer', async () => {
  const k = setup();
  k.start();
  const [child] = k.spawned;
  let ended = null;
  k.deck.press('default', 'main', '3,0').then(() => { ended = 'ok'; }, e => { ended = e.message; });
  child.says('volume 40 0\nfgx chrome 0 X\nerror: x\nbat\nhello\n\n');
  await settle();
  assert.equal(ended, null);
  assert.deepEqual([k.profiles, k.volumes, k.deck.battery.list()], [[], [], []]);
  assert.deepEqual(k.deck.foreground(), { app: '', fullscreen: false });
  child.says('err Access is denied.\n');
  await settle();
  assert.equal(ended, 'Access is denied.');
});

// ---------- prefs.json, as main.js reads it ----------

test('a JSON file is read the same with and without a byte order mark', () => {
  const dir = folder('edge-json-');
  const file = path.join(dir, 'prefs.json');
  const yours = { native: false, mouseLock: false, other: ['kept'] };
  for (const text of [JSON.stringify(yours), BOM + JSON.stringify(yours), BOM + JSON.stringify(yours, null, 2).replace(/\n/g, '\r\n') + '\r\n']) {
    fs.writeFileSync(file, text);
    assert.deepEqual(parseJsonFile(file), yours);
    // What main.js starts from when it saves one choice: with {} here, that save would drop all the others.
    assert.deepEqual(readJson(file, {}), yours);
  }
  // Only at the very start is it taken off.
  fs.writeFileSync(file, `{ "a": "${BOM}b" }`);
  assert.deepEqual(readJson(file, {}), { a: BOM + 'b' });
});

test('a JSON file that is not there, or is not JSON, gives the fallback, and says why when asked straight', () => {
  const dir = folder('edge-json-');
  const file = path.join(dir, 'prefs.json');
  assert.deepEqual(readJson(file, { fallback: 1 }), { fallback: 1 });
  assert.throws(() => parseJsonFile(file), /ENOENT/);
  for (const text of ['', BOM, '{ "native": fal', BOM + BOM + '{}']) {
    fs.writeFileSync(file, text);
    assert.equal(readJson(file, null), null);
    assert.throws(() => parseJsonFile(file), SyntaxError);
  }
});

test('main.js reads prefs.json with that same reader, and has none of its own', () => {
  // main.js needs Electron to run, so this looks at its text.
  const main = fs.readFileSync(path.join(DASH, 'main.js'), 'utf8');
  assert.match(main, /^const \{ readJson \} = require\('\.\/json-file'\);/m);
  assert.doesNotMatch(main, /JSON\.parse\(/);
  assert.match(main, /function setPref\(key, value\) \{ const p = readJson\(PREFS, \{\}\);/);
});
