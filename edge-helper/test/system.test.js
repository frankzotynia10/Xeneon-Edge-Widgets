'use strict';
// system.js itself: its own text runs here with a web server, processes and timers that are made up. No port is opened
// and nothing is started. Its files (sleep.json, system.log) are in a folder of their own.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { EventEmitter } = require('node:events');
const { fakes, epipe } = require('./fakes');

const HELPER = path.resolve(__dirname, '..');
const SYSTEM = fs.readFileSync(path.join(HELPER, 'system.js'), 'utf8');
const folders = [];
test.after(() => { for (const dir of folders) fs.rmSync(dir, { recursive: true, force: true }); });

// Runs system.js as the combined helper does. `config`: what is in sleep.json. `exe`: whether edge-native.exe is there.
function helper({ config, exe = true } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-system-'));
  folders.push(root);
  const dir = path.join(root, 'edge-helper'), exeFile = path.join(root, 'edge-native', 'edge-native.exe'), configFile = path.join(dir, 'sleep.json');
  for (const d of [dir, path.dirname(exeFile)]) fs.mkdirSync(d, { recursive: true });
  if (exe) fs.writeFileSync(exeFile, '');
  if (config !== undefined) fs.writeFileSync(configFile, config);

  const k = Object.assign(fakes(), { dir, exeFile, configFile, servers: [], watches: [] });
  const modules = {
    child_process: { spawn: k.spawn },
    http: { createServer: handler => { const s = Object.assign(new EventEmitter(), { handler, listen: (port, host) => { s.at = `${host}:${port}`; } }); k.servers.push(s); return s; } },
    fs: { ...fs, watch: (file, changed) => { k.watches.push({ file, changed }); } }
  };
  const module_ = { exports: {} };
  const names = { require: name => modules[name] || require(name.startsWith('.') ? path.join(HELPER, name) : name), module: module_, __dirname: dir, setTimeout: k.setTimeout, clearTimeout: k.clearTimeout };
  new Function(...Object.keys(names), SYSTEM)(...Object.values(names));
  k.stop = module_.exports.stop;
  k.log = () => fs.readFileSync(path.join(dir, 'system.log'), 'utf8').split('\n').filter(Boolean).map(l => l.replace(/^\[[^\]]*\] /, ''));
  // Asks for a page: [status, body, headers].
  k.get = (url, headers = {}, method = 'GET') => {
    let answer; const res = { writeHead: (code, h = {}) => { answer = [code, undefined, h]; }, end: body => { answer[1] = body && JSON.parse(body); } };
    k.servers[0].handler({ url, headers, method }, res);
    return answer;
  };
  return k;
}
const page = (k, ...args) => k.get(...args).slice(0, 2);

test('the sleep cover starts on the exe, and on the script without one or with "native": false in sleep.json', () => {
  for (const config of [undefined, '{}', '{ "native": true }', 'nonsense']) {
    const k = helper({ config });
    assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [[k.exeFile, ['sleep', '--config', k.configFile]]], config);
    assert.deepEqual(k.log(), ['Started sleep cover (pid 9000) via edge-native']);
    assert.deepEqual(k.servers.map(s => s.at), ['127.0.0.1:6792', '::1:6792']);
  }
  for (const options of [{ exe: false }, { config: '{ "native": false }' }, { config: '\uFEFF{\r\n  "wallpaper": "C:\\Pictures\\a.jpg",\r\n  "native": false\r\n}\r\n' }]) {
    const k = helper(options);
    assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [['powershell.exe', ['-NoProfile', '-NonInteractive', '-STA', '-ExecutionPolicy', 'Bypass', '-File', path.join(k.dir, 'sleep.ps1'), '-ConfigPath', k.configFile]]]);
    assert.deepEqual(k.log(), ['Started sleep cover (pid 9000) via powershell']);
  }
});

test('a missing sleep.json is written with the defaults, and one that is there is left as it is', () => {
  const k = helper();
  assert.deepEqual(JSON.parse(fs.readFileSync(k.configFile, 'utf8')), { hotkey: 'ctrl+alt+shift+f10', wallpaper: '', dim: 0.88, clock: true, tapToWake: true, screenWidth: 2560, screenHeight: 720 });
  for (const config of ['', '{ "dim": 0.5', '{ "native": false }']) assert.equal(fs.readFileSync(helper({ config }).configFile, 'utf8'), config);
});

test('the pages turn the cover on and off, and tell whether it is', async () => {
  const k = helper(), [child] = k.spawned;
  for (const [url, command] of [['/sleep', 'sleep'], ['/wake', 'wake'], ['/sleep/toggle', 'toggle']]) assert.deepEqual(page(k, url), [200, { ok: true, command }], url);
  assert.equal(child.got, 'sleep\nwake\ntoggle\n');
  assert.deepEqual(page(k, '/sleep/status'), [200, { sleeping: false, running: true }]);
  await k.says(child, 'info hotkey off', 'state awake', 'state sleeping');
  assert.deepEqual(page(k, '/sleep/status'), [200, { sleeping: true, running: true }]);
  assert.deepEqual(k.log().slice(1), ['sleep: info hotkey off', 'Edge cover on']);
});

test('without a process the pages say so, and a command to one that just died is only lost', async () => {
  const k = helper(), [child] = k.spawned;
  await k.says(child, 'state sleeping');
  child.alive = false;
  assert.deepEqual(page(k, '/wake'), [200, { ok: true, command: 'wake' }]);
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  k.ends(child);
  assert.deepEqual(page(k, '/sleep'), [503, { ok: false, command: 'sleep' }]);
  assert.deepEqual(page(k, '/sleep/status'), [200, { sleeping: false, running: false }]);
  assert.deepEqual(k.timers.map(t => t.ms), [5000]);
  k.tick();
  assert.deepEqual(page(k, '/sleep'), [200, { ok: true, command: 'sleep' }]);
  assert.equal(k.spawned[1].got, 'sleep\n');
});

test('another website can\'t work the cover', () => {
  const k = helper(), [child] = k.spawned;
  assert.deepEqual(k.get('/sleep', { origin: 'https://example.com' })[0], 403);
  assert.deepEqual(k.get('/sleep', { 'sec-fetch-site': 'cross-site' })[0], 403);
  assert.equal(child.got, '');
  for (const origin of ['null', 'file://', 'http://localhost:6790']) assert.equal(k.get('/sleep', { origin })[0], 200, origin);
});

test('an edit of sleep.json is passed on once it has been quiet for 300 ms', () => {
  const k = helper({ config: '{}' }), [child] = k.spawned, [watch] = k.watches;
  assert.equal(watch.file, k.configFile);
  watch.changed(); watch.changed(); watch.changed();
  assert.deepEqual(k.timers.map(t => t.ms), [300]);
  assert.equal(child.got, '');
  k.tick();
  assert.equal(child.got, 'reload\n');
  // "native" counts from the next start of the helper: the cover that runs stays what it is.
  fs.writeFileSync(k.configFile, '{ "native": false }');
  watch.changed(); k.tick(); k.ends(child); k.tick();
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'exe']);
});

test('stop() ends the cover for good', () => {
  const k = helper(), [child] = k.spawned;
  k.stop();
  assert.deepEqual([child.got, child.kills], ['quit\n', 1]);
  k.ends(child, null);
  assert.deepEqual([k.spawned.length, k.timers.length], [1, 0]);
});
