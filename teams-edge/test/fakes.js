'use strict';
// Made-up processes and timers for the tests in this folder. No process is started.
const { EventEmitter } = require('node:events');
const { PassThrough } = require('node:stream');

// `f.spawned` is every process that was asked for, `f.timers` what is waiting. `f.exe` and `f.script` say how the next
// launch of each goes: 'ok', 'throw' (spawn throws) or 'nopid' (a process without a pid, and the error afterwards).
function fakes() {
  const f = { time: 0, spawned: [], timers: [], lateErrors: [], exe: 'ok', script: 'ok' };
  f.spawn = (file, args, options) => {
    const kind = file === 'powershell.exe' ? 'script' : 'exe', ok = f[kind] === 'ok';
    if (f[kind] === 'throw') throw new Error(`spawn ${file} UNKNOWN`);
    const child = Object.assign(new EventEmitter(), { kind, file, args, options, alive: ok, kills: 0, lines: [], pid: ok ? 8000 + f.spawned.length : undefined,
      stdout: new PassThrough(), stderr: new PassThrough(), kill() { child.kills++; return child.alive; } });
    // As Node's: it says it is writable until the process is known to be gone, and an 'error' nobody listens to is thrown.
    child.stdin = Object.assign(new EventEmitter(), { writable: true, ended: false,
      write(text) { if (!child.alive) { child.lost = (child.lost || 0) + 1; return false; } child.lines.push(...text.split('\n').filter(Boolean)); return true; },
      end() { child.stdin.ended = true; child.stdin.writable = false; } });
    f.spawned.push(child);
    if (!ok) f.lateErrors.push(() => child.emit('error', new Error(`spawn ${file} ENOENT`)));
    return child;
  };
  f.setTimeout = (fn, ms) => { f.timers.push({ at: f.time + ms, ms, fn }); };
  f.settle = () => new Promise(resolve => setImmediate(() => setImmediate(resolve)));
  // The bridge says something, on stdout or on stderr.
  f.says = async (child, ...messages) => { for (const m of messages) child.stdout.write((typeof m === 'string' ? m : JSON.stringify(m)) + '\n'); await f.settle(); };
  f.complains = async (child, text) => { child.stderr.write(text + '\n'); await f.settle(); };
  // The bridge is gone, and then Node says so. In between, a line written to it is lost.
  f.dies = child => { child.alive = false; };
  f.ends = (child, code = 1, ms = 60_000) => { f.time += ms; child.alive = false; child.stdin.writable = false; child.emit('exit', code); };
  // The next wait of `ms` is over. The helper's other waits (for Teams' own API) stay where they are.
  f.tick = ms => { const at = f.timers.findIndex(t => t.ms === ms); const [t] = f.timers.splice(at, 1); f.time = Math.max(f.time, t.at); t.fn(); };
  return f;
}
const epipe = () => Object.assign(new Error('write EPIPE'), { code: 'EPIPE' });

module.exports = { fakes, epipe };
