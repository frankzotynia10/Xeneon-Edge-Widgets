'use strict';
// Made-up processes and timers for the sleep cover's tests in this folder. No process is started.
const { EventEmitter } = require('node:events');
const { PassThrough } = require('node:stream');

// `f.spawned` is every process that was asked for, `f.timers` what is waiting. `f.exe` and `f.script` say how the next
// launch of each goes: 'ok', 'throw' (spawn throws) or 'nopid' (a process without a pid, and the error afterwards).
function fakes() {
  const f = { time: 0, spawned: [], timers: [], lateErrors: [], exe: 'ok', script: 'ok' };
  f.spawn = (file, args, options) => {
    const kind = file === 'powershell.exe' ? 'script' : 'exe', ok = f[kind] === 'ok';
    if (f[kind] === 'throw') throw new Error(`spawn ${file} UNKNOWN`);
    const child = Object.assign(new EventEmitter(), { kind, file, args, options, alive: ok, kills: 0, got: '', pid: ok ? 9000 + f.spawned.length : undefined,
      stdout: new PassThrough(), stderr: new PassThrough(), kill() { child.kills++; return child.alive; } });
    // As Node's: it says it is writable until the process is known to be gone, and an 'error' nobody listens to is thrown.
    child.stdin = Object.assign(new EventEmitter(), { writable: true, write(text) { if (child.alive) child.got += text; return child.alive; } });
    f.spawned.push(child);
    if (!ok) f.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  f.setTimeout = (fn, ms) => { const t = { at: f.time + ms, ms, fn }; f.timers.push(t); return t; };
  f.clearTimeout = t => { f.timers = f.timers.filter(x => x !== t); };
  f.settle = () => new Promise(resolve => setImmediate(() => setImmediate(resolve)));
  // The cover says something.
  f.says = async (child, ...lines) => { for (const l of lines) child.stdout.write(l + '\r\n'); await f.settle(); };
  f.ends = (child, code = 1, ms = 60_000) => { f.time += ms; child.alive = false; child.stdin.writable = false; child.emit('exit', code); };
  f.tick = () => { f.timers.sort((a, b) => a.at - b.at); const t = f.timers.shift(); f.time = Math.max(f.time, t.at); t.fn(); };
  return f;
}
const epipe = () => Object.assign(new Error('write EPIPE'), { code: 'EPIPE' });

module.exports = { fakes, epipe };
