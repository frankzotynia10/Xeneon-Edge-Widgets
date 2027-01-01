'use strict';
// For the tests in this folder: helper/index.js with a web server, widgets, processes, timers and a pipe that are made
// up. No port is opened and nothing is started. Its files (helper.log) are in a folder of their own.
const fs = require('fs'), os = require('os'), path = require('path');
const { EventEmitter } = require('node:events');
const { PassThrough } = require('node:stream');

const HELPER = path.resolve(__dirname, '..', 'helper');
const INDEX = fs.readFileSync(path.join(HELPER, 'index.js'), 'utf8');
const folders = [];
const settle = () => new Promise(resolve => setImmediate(() => setImmediate(resolve)));

// `t.tick(ms)` lets that much time pass: what was due by then runs, in order.
function timers() {
  const t = { time: 0, list: [] };
  t.setTimeout = (fn, ms) => { const one = { at: t.time + ms, fn }; t.list.push(one); return one; };
  t.clearTimeout = one => { t.list = t.list.filter(x => x !== one); };
  t.tick = ms => {
    const until = t.time + ms;
    for (let next; (next = t.list.filter(x => x.at <= until).sort((a, b) => a.at - b.at)[0]);) { t.clearTimeout(next); t.time = next.at; next.fn(); }
    t.time = until;
  };
  return t;
}

// Runs index.js as the combined helper does. Everything it wrote is in k: k.uia, k.media and k.audio are the processes
// (`lines`: what was written to each), k.pipe the last connection to apple-music-rust (`sent`: the commands).
function helper({ index = INDEX } = {}) {
  const dir = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'edge-music-')), 'apple-music-edge', 'helper');
  folders.push(path.resolve(dir, '..', '..'));
  fs.mkdirSync(dir, { recursive: true });
  const t = timers(), k = { t, dials: 0, appOpen: false };

  const spawn = (file, args) => {
    const child = Object.assign(new EventEmitter(), { pid: 8000, lines: [], stdout: new PassThrough(), stderr: new PassThrough(), kill() {} });
    child.stdin = Object.assign(new EventEmitter(), { writable: true, write(text) { child.lines.push(text.trimEnd()); return true; }, end() {} });
    child.says = async msg => { child.stdout.write(JSON.stringify(msg) + '\n'); await settle(); };
    k[{ 'uia.ps1': 'uia', 'smtc.ps1': 'media', 'audio.ps1': 'audio' }[path.basename(args[args.indexOf('-File') + 1])]] = child;
    return child;
  };
  const connect = () => {
    k.dials++;
    const s = Object.assign(new EventEmitter(), { sent: [], write(text) { s.sent.push(JSON.parse(text)); return true; }, destroy() { s.destroyed = true; s.emit('close'); } });
    s.says = async (...messages) => { for (const m of messages) s.emit('data', Buffer.from(JSON.stringify(m) + '\n')); await settle(); };
    if (k.appOpen) k.pipe = s;
    else setImmediate(() => { s.emit('error', new Error('connect ENOENT')); s.emit('close'); });
    return s;
  };
  class WebSocketServer extends EventEmitter { constructor() { super(); this.clients = new Set(); k.wss = this; } }
  class Clock extends Date { static now() { return 1_000_000 + t.time; } }
  const modules = {
    ws: { WebSocketServer }, child_process: { spawn }, net: { connect },
    http: { createServer: () => Object.assign(new EventEmitter(), { listen() {} }) }
  };
  const load = Object.assign(name => modules[name] || require(name.startsWith('.') ? path.join(HELPER, name) : name), { main: {} });
  const module_ = { exports: {} };
  const names = { require: load, module: module_, __dirname: dir, console: { log() {} }, Date: Clock, setTimeout: t.setTimeout, clearTimeout: t.clearTimeout,
    setImmediate: fn => fn(), fetch: async () => { throw new Error('no network in the tests'); } };
  new Function(...Object.keys(names), index)(...Object.values(names));
  k.stop = module_.exports.stop;
  k.log = () => fs.readFileSync(path.join(dir, 'helper.log'), 'utf8').split('\n').filter(Boolean).map(l => l.replace(/^\[[^\]]*\] /, ''));
  // A widget that connects. `got`: what it was sent, `state`: the last state of it.
  k.widget = () => {
    const ws = Object.assign(new EventEmitter(), { readyState: 1, got: [], send(text) { const m = JSON.parse(text); ws.got.push(m); if (m.type === 'state') ws.state = m.state; } });
    k.wss.clients.add(ws);
    k.wss.emit('connection', ws, { headers: {} });
    ws.says = async m => { ws.emit('message', JSON.stringify(m)); await settle(); };
    return ws;
  };
  return k;
}
function cleanUp() { for (const dir of folders) fs.rmSync(dir, { recursive: true, force: true }); }

module.exports = { helper, timers, settle, cleanUp };
