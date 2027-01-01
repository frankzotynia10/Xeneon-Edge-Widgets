// The Deck's key sender: the process that presses the Deck's keys, sets the volumes, and reports the app in front,
// the volumes and the batteries. It is edge-native.exe (edge-native deck) or, without it, the PowerShell script
// deck-keys.ps1: both take the same lines and answer with the same lines. deckBridge (edge-helper/native.js) picks
// which one runs, starts it, and starts it again when it stops. This sends it commands and reads what it says.
'use strict';
const { deckBridge } = require('../edge-helper/native.js');

// Takes deckBridge's options but `stopping` (the dashboard never stops its key sender) and `started`, and:
//   started()   a new process runs. It knows nothing of the one before it: which apps to watch, say.
//   line(text)  a line the running process printed that is not the answer to a command: fg, vol, avol, bats.
// Returns { start, command }.
function keySender({ started, line, ...options }) {
  for (const [k, v] of Object.entries({ started, line })) if (typeof v !== 'function') throw new TypeError(`keySender: option "${k}" must be a function`);
  const { log } = options;
  // For each process, one for each command it has not answered yet, oldest first: a process answers its commands in
  // order, each with one "ok" or "err <why>". Each has a list of its own, because Node may hand over the last of what
  // a process wrote after it reported the exit, when the next one has commands waiting: those are not answered by it.
  const unanswered = new WeakMap();

  const bridge = deckBridge({
    ...options,
    stopping: () => false,
    started: child => {
      const pending = [];
      unanswered.set(child, pending);
      let buf = '', stopped = false;
      child.stdout.on('data', d => {
        buf += d.toString('utf8');
        let i;
        while ((i = buf.indexOf('\n')) >= 0) {
          const text = buf.slice(0, i).trim(); buf = buf.slice(i + 1);
          // An answer is "ok", "err" or "err <why>", and nothing that merely starts like one ("error: ...").
          if (text === 'ok' || text === 'err' || text.startsWith('err ')) {
            const cb = pending.shift();
            if (cb) cb(text === 'ok' ? null : new Error(text.slice(4)));
          } else if (text && !stopped) line(text);   // from one that stopped it is old news: the next one tells all of it anew
        }
      });
      child.stderr.on('data', d => log('Deck keys: ' + d.toString().trim()));
      // Whatever it had not answered, it never will.
      child.on('exit', () => { stopped = true; for (const cb of pending.splice(0)) cb(new Error('key sender stopped')); });
      started();
    }
  });

  // Sends one line. Resolves on "ok", and rejects with what came after "err", or when the process stops first.
  // A command that comes while nothing runs starts the process now, without waiting for the restart that is due.
  function command(text) {
    return new Promise((resolve, reject) => {
      bridge.start();
      const child = bridge.child();
      const pending = child && unanswered.get(child);
      // Nothing to write to: it could not be launched, and what runs in its place is not there yet.
      if (!pending || !child.stdin) return reject(new Error('key sender stopped'));
      pending.push(err => (err ? reject(err) : resolve()));
      child.stdin.write(text + '\n');
    });
  }

  return { start: bridge.start, command };
}

module.exports = { keySender };
