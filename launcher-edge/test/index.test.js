'use strict';
// helper/index.js itself: its own text runs here with a web server, widgets and processes that are made up. No port is
// opened and nothing is started. Its files (config.json, helper.log, icons) are in a folder of their own.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { EventEmitter } = require('node:events');
const { fakes } = require('./fakes');

const HELPER = path.resolve(__dirname, '..', 'helper');
const INDEX = fs.readFileSync(path.join(HELPER, 'index.js'), 'utf8');
const APPS = [{ id: 'Maker.Notes!App', name: 'Notes', target: '' }, { id: 'Chat', name: 'Chät', target: 'C:\\Chat\\chat.exe' }];
const folders = [];
test.after(() => { for (const dir of folders) fs.rmSync(dir, { recursive: true, force: true }); });

// Runs index.js as the combined helper does. `config`: what is in config.json. `exe`: whether edge-native.exe is there.
function helper({ config, exe = true } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-launcher-'));
  folders.push(root);
  const dir = path.join(root, 'launcher-edge', 'helper'), exeFile = path.join(root, 'edge-native', 'edge-native.exe');
  for (const d of [dir, path.dirname(exeFile)]) fs.mkdirSync(d, { recursive: true });
  if (exe) fs.writeFileSync(exeFile, '');
  if (config !== undefined) fs.writeFileSync(path.join(dir, 'config.json'), config);

  const k = Object.assign(fakes(), { dir, exeFile, servers: [] });
  class WebSocketServer extends EventEmitter { constructor() { super(); this.clients = new Set(); k.wss = this; } }
  const modules = {
    ws: { WebSocketServer }, child_process: { spawn: k.spawn },
    http: { createServer: handler => { const s = Object.assign(new EventEmitter(), { handler, listen: (port, host) => { s.at = `${host}:${port}`; } }); k.servers.push(s); return s; } }
  };
  const load = Object.assign(name => modules[name] || require(name.startsWith('.') ? path.join(HELPER, name) : name), { resolve: name => name, main: {} });
  const module_ = { exports: {} };
  const names = { require: load, module: module_, __dirname: dir, process: { on() { throw new Error('hosted: the combined helper does this'); } }, setTimeout: k.setTimeout, setInterval: k.setInterval, clearInterval: k.clearInterval };
  new Function(...Object.keys(names), INDEX)(...Object.values(names));
  k.stop = module_.exports.stop;
  k.log = () => fs.readFileSync(path.join(dir, 'helper.log'), 'utf8').split('\n').filter(Boolean).map(l => l.replace(/^\[[^\]]*\] /, ''));
  // A widget that connects.
  k.widget = () => {
    const ws = Object.assign(new EventEmitter(), { readyState: 1, got: [], send: text => ws.got.push(JSON.parse(text)) });
    k.wss.clients.add(ws);
    k.wss.emit('connection', ws, {});
    ws.says = m => ws.emit('message', JSON.stringify(m));
    ws.leaves = () => { k.wss.clients.delete(ws); ws.readyState = 3; ws.emit('close'); };
    return ws;
  };
  return k;
}
const state = (ready, apps) => ({ type: 'state', state: { ready, apps } });

test('the helper starts its bridge on the exe, and on the script without one or with "native": false in config.json', () => {
  for (const config of [undefined, '{}', '{ "native": true }']) {
    const k = helper({ config });
    assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [[k.exeFile, ['launcher']]], config);
    assert.deepEqual(k.log(), ['Started app launcher bridge (pid 8000) via edge-native']);
    assert.deepEqual(k.servers.map(s => s.at), ['127.0.0.1:6794', '::1:6794']);
  }
  for (const options of [{ exe: false }, { config: '{ "native": false }' }, { config: '\uFEFF{\r\n  "native": false\r\n}\r\n' }]) {
    const k = helper(options);
    assert.deepEqual(k.spawned.map(c => [c.file, c.args]), [['powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(k.dir, 'launcher.ps1')]]]);
    assert.deepEqual(k.log(), ['Started app launcher bridge (pid 8000) via powershell']);
  }
});

test('a config.json that can\'t be read is said so, and the exe runs', () => {
  const k = helper({ config: '{ "native": fal' });
  assert.equal(k.spawned[0].file, k.exeFile);
  assert.match(k.log()[0], /^config\.json can't be read, so nothing in it counts: ./);
});

test('a widget gets its apps with their names, icons and dots, as they become known', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  ws.says({ action: 'config', ids: ['CHAT', 'gone', '', 5] });
  assert.deepEqual(child.lines, [{ cmd: 'apps' }, { cmd: 'watch', ids: [] }, { cmd: 'watch', ids: ['CHAT', 'gone'] }]);
  assert.deepEqual(ws.got.splice(0), [state(false, { CHAT: { missing: true }, gone: { missing: true } })]);

  await k.says(child, { type: 'apps', apps: APPS });
  const icon = child.lines[3];
  assert.deepEqual(child.lines.slice(3), [{ cmd: 'icon', id: 'Chat', out: path.join(k.dir, 'icons', '7ecde348ff9cda2c.png') }, { cmd: 'watch', ids: ['CHAT', 'gone'] }]);
  const chat = (icon, running) => state(true, { CHAT: { name: 'Chät', icon, running }, gone: { missing: true } });
  assert.deepEqual(ws.got.splice(0), [chat('', false)]);
  await k.says(child, { type: 'running', ids: ['CHAT'] });
  assert.deepEqual(ws.got.splice(0), [chat('', true)]);

  fs.mkdirSync(path.dirname(icon.out));
  fs.writeFileSync(icon.out, 'png');
  await k.says(child, { type: 'icon', id: 'Chat', ok: true });
  assert.deepEqual(ws.got.splice(0), [chat('/icon/7ecde348ff9cda2c.png', true)]);
  const answer = await new Promise(done => { let head; k.servers[0].handler({ url: '/icon/7ecde348ff9cda2c.png', headers: {} }, { writeHead: (code, h) => { head = [code, h && h['content-type']]; }, end: body => done([...head, String(body)]) }); });
  assert.deepEqual(answer, [200, 'image/png', 'png']);
  assert.ok(k.log().includes('2 Start menu apps'));
});

test('only an app from the list is launched', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  await k.says(child, { type: 'apps', apps: APPS });
  const before = child.lines.length;
  ws.says({ action: 'launch', id: 'C:\\Windows\\System32\\cmd.exe' });
  ws.says({ action: 'launch', id: 5 });
  assert.equal(child.lines.length, before);
  ws.says({ action: 'launch', id: 'chat' });
  ws.says({ action: 'refreshApps' });
  assert.deepEqual(child.lines.slice(before), [{ cmd: 'launch', id: 'chat' }, { cmd: 'apps' }]);
  assert.deepEqual(k.log().slice(-2), ['Refused launch of unknown app: C:\\Windows\\System32\\cmd.exe', 'Launch: Chät']);
});

test('the apps of all widgets are watched, each once, and those of one that leaves no more', async () => {
  const k = helper(), one = k.widget(), two = k.widget(), [child] = k.spawned;
  one.says({ action: 'config', ids: ['Chat', 'gone'] });
  two.says({ action: 'config', ids: ['Maker.Notes!App', 'Chat'] });
  assert.deepEqual(child.lines.at(-1), { cmd: 'watch', ids: ['Chat', 'gone', 'Maker.Notes!App'] });
  one.leaves();
  assert.deepEqual(child.lines.at(-1), { cmd: 'watch', ids: ['Maker.Notes!App', 'Chat'] });
  // The bridge stops: the next one hears of them too.
  k.ends(child);
  k.tick();
  assert.deepEqual(k.spawned[1].lines, [{ cmd: 'apps' }, { cmd: 'watch', ids: ['Maker.Notes!App', 'Chat'] }]);
});

test('stop() ends the bridge for good', () => {
  const k = helper(), [child] = k.spawned;
  k.stop();
  assert.deepEqual([child.stdin.ended, child.kills, k.intervals[0].on], [true, 1, false]);
  k.ends(child, null);
  assert.deepEqual([k.spawned.length, k.timers.length], [1, 0]);
});
