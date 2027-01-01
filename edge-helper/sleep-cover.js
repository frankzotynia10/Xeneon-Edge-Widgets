// The sleep cover over the Edge: the process that draws it and has its hotkey. It is edge-native.exe (edge-native sleep)
// or, without it, the PowerShell script sleep.ps1: both read sleep.json, and take and print the same lines.
// sleepCoverBridge (native.js) picks which one runs, starts it, and starts it again when it stops. system.js has the web
// side.
'use strict';
const fs = require('fs');
const readline = require('readline');
const { sleepCoverBridge } = require('./native.js');

// What "native" in sleep.json says: true, false, or undefined when it says nothing. It is looked for as the script and
// edge-native look for the other keys, because the file doesn't have to be good JSON for those: a path with single
// backslashes or a comment must not bring the exe back.
function nativeIn(file) {
  let bytes; try { bytes = fs.readFileSync(file); } catch { return undefined; }
  // Without its zeros, UTF-16 (which PowerShell's ">" writes) reads like UTF-8 here: the key is plain ASCII.
  const text = bytes.toString('latin1').replace(/\0/g, '');
  const found = /"native"\s*:\s*(true|false)/.exec(text);
  return found ? found[1] === 'true' : undefined;
}

// Takes sleepCoverBridge's options but `stopping` and `started`. Returns:
//   start()     starts it
//   stop()      stops it for good
//   send(cmd)   hands over sleep, wake, toggle or reload. Returns whether there was a process to hand it to
//   sleeping()  whether the cover is on
//   running()   whether there is a process
function sleepCover(options) {
  const { log } = options;
  let sleeping = false, stopping = false;

  const bridge = sleepCoverBridge({ ...options, stopping: () => stopping, started });
  // A process without a pid is one that could not be launched, which Node has yet to report.
  const running = () => bridge.child() !== null && bridge.child().pid !== undefined;

  function started(child) {
    readline.createInterface({ input: child.stdout }).on('line', line => {
      if (line === 'state sleeping' || line === 'state awake') {
        // What it said last can come after its end.
        if (bridge.child() !== child) return;
        const now = line === 'state sleeping';
        if (now !== sleeping) log(now ? 'Edge cover on' : 'Edge cover off');
        sleeping = now;
      } else if (line.trim()) log('sleep:', line.trim());
    });
    readline.createInterface({ input: child.stderr }).on('line', l => { if (l.trim()) log('sleep stderr:', l.trim()); });
    child.on('exit', () => { sleeping = false; });   // and the cover is gone with it
  }

  function send(cmd) {
    if (!running() || !bridge.child().stdin.writable) return false;
    bridge.child().stdin.write(cmd + '\n');
    return true;
  }

  function stop() {
    stopping = true;
    send('quit');
    if (running()) { try { bridge.child().kill(); } catch { /* ignore */ } }
  }

  return { start: () => bridge.start(), stop, send, sleeping: () => sleeping, running };
}

module.exports = { sleepCover, nativeIn };
