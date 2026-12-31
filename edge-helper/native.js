// edge-native.exe, the small native program in ../edge-native: where it is, whether it or the PowerShell script
// runs Apple Music's media bridge, and keeping that bridge running. Shared by the helpers that use the exe.
'use strict';
const path = require('path');

// dir is a helper's own folder (<root>/<widget>-edge/helper).
// The installer puts the exe in <install root>/edge-native; in a checkout it's where cargo builds it.
function findNative(dir, exists) {
  const home = path.join(dir, '..', '..', 'edge-native');
  return [path.join(home, 'edge-native.exe'), path.join(home, 'target', 'release', 'edge-native.exe')].find(p => exists(p)) || null;
}

const RESTART_MS = 3000;     // a bridge that stopped is started again after this long
const RELAUNCH_MS = 30000;   // a script that could not even be launched is tried again after this long
const SHORT_RUN_MS = 10000;  // an exe that stops sooner than this didn't really run
const SHORT_RUNS = 3;        // this many of those in a row, and the script takes over

// smtc.ps1 reads appMatch as a regular expression and edge-native reads it as plain names. Only a value that means
// the same to both goes to the exe: names separated by "|", each made of letters, digits, spaces, "-" and "_".
function isPlainNames(appMatch) {
  return typeof appMatch === 'string' && /^[A-Za-z0-9 _-]+(\|[A-Za-z0-9 _-]+)*$/.test(appMatch);
}

// Every option has to be handed in under its own name: a misspelled or forgotten one must not go unnoticed.
// Without `native`, "native": false in config.json would quietly be ignored and the exe used anyway.
function checkOptions(options) {
  const unknown = Object.keys(options).find(k => !['dir', 'native', 'appMatch', 'exists', 'log', 'stopping', 'now'].includes(k));
  if (unknown) throw new TypeError(`mediaBridgeChooser: unknown option "${unknown}"`);
  for (const k of ['native', 'appMatch']) if (!(k in options)) throw new TypeError(`mediaBridgeChooser: option "${k}" is missing (hand it in, also when it is not set)`);
  if (typeof options.dir !== 'string') throw new TypeError('mediaBridgeChooser: option "dir" must be a string');
  for (const k of ['exists', 'log', 'stopping']) if (typeof options[k] !== 'function') throw new TypeError(`mediaBridgeChooser: option "${k}" must be a function`);
}

// Decides what runs the media bridge each time it is started: edge-native.exe when it can, else smtc.ps1.
// It starts nothing itself. The helper asks next() what to run, runs it, and reports back how that went:
//   next()                   -> a run { via, file, args } to spawn now, or null while the helper is stopping
//   launchFailed(run, error) -> the run never started: a run to spawn right away in its place, or how many ms to
//                               wait before asking next() again, or null while the helper is stopping
//   exited(run, code)        -> the run stopped: how many ms to wait before asking next() again, or null
// Everything that touches the PC is handed in, so tests can fake it: dir (the helper's folder), native
// (config.native), appMatch, exists (is there a file at this path), log, stopping (is the helper shutting down).
function mediaBridgeChooser(options) {
  checkOptions(options);
  const { dir, native, appMatch, exists, log, stopping, now = Date.now } = options;
  let scriptOnly = native === false;  // once true, it stays true until the helper restarts
  let shortRuns = 0;

  // Exactly what the helper ran before there was an exe.
  const script = () => ({
    via: 'powershell', file: 'powershell.exe',
    args: ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(dir, 'smtc.ps1'), '-AppMatch', appMatch],
    startedAt: now()
  });

  function next() {
    if (stopping()) return null;
    if (!scriptOnly && !isPlainNames(appMatch)) {
      scriptOnly = true;
      log(`Media bridge: appMatch ${JSON.stringify(appMatch)} is not a plain list of names, so PowerShell (smtc.ps1) runs it instead of edge-native`);
    }
    // Looked for at every start, so an exe that gets built or installed later is picked up.
    const exe = scriptOnly ? null : findNative(dir, exists);
    if (!exe) return script();
    return { via: 'edge-native', file: exe, args: ['smtc', '--app-match', appMatch], startedAt: now() };
  }

  function launchFailed(run, error) {
    if (run.via !== 'edge-native') {
      if (stopping()) {
        log(`Media bridge failed to launch via ${run.via}:`, error.message);
        return null;
      }
      // There is nothing else to run it with. One line per try, so two a minute at most.
      log(`Media bridge failed to launch via ${run.via}, trying again in ${RELAUNCH_MS / 1000}s:`, error.message);
      return RELAUNCH_MS;
    }
    scriptOnly = true;
    if (stopping()) {
      log('Media bridge failed to launch via edge-native:', error.message);
      return null;
    }
    log('Media bridge failed to launch via edge-native, using powershell instead:', error.message);
    return script();
  }

  function exited(run, code) {
    if (stopping()) return null;
    log(`Media bridge exited (code ${code}), restarting in ${RESTART_MS / 1000}s`);
    // Only the exe is counted, and only until it has lost its place: the script is restarted for as long as it takes.
    if (run.via === 'edge-native' && !scriptOnly) {
      shortRuns = now() - run.startedAt < SHORT_RUN_MS ? shortRuns + 1 : 0;
      if (shortRuns >= SHORT_RUNS) {
        scriptOnly = true;
        log(`Media bridge: edge-native stopped within ${SHORT_RUN_MS / 1000}s of starting, ${SHORT_RUNS} times in a row. PowerShell (smtc.ps1) runs it from here on, until the helper restarts`);
      }
    }
    return RESTART_MS;
  }

  return { next, launchFailed, exited };
}

// Keeps the media bridge running: starts what the chooser says, and starts it again when it stops or could not be
// launched. Takes the chooser's options, and what does the running, handed in so tests can fake that too:
//   spawn      child_process.spawn
//   setTimeout the timer a restart waits on
//   started    called with every child process that started, for the helper to read its output
// Returns { start, child }: start() is called once by the helper, child() is the bridge's process or null.
// There is never more than one bridge, and unless the helper is stopping there is always one running or on its way.
function mediaBridge(options) {
  const { spawn, setTimeout, started, ...rest } = options;
  for (const [k, v] of Object.entries({ spawn, setTimeout, started })) if (typeof v !== 'function') throw new TypeError(`mediaBridge: option "${k}" must be a function`);
  const chooser = mediaBridgeChooser(rest);
  const { log } = rest;
  let bridge = null;

  function start(run = chooser.next()) {
    if (!run) return;   // the helper is stopping
    let child, over = false;
    // Without a pid it never started. The exe is then replaced by the script right away, and the script is tried again later.
    const neverStarted = e => {
      if (over) return;
      over = true;
      if (bridge === child) bridge = null;
      const instead = chooser.launchFailed(run, e);
      if (typeof instead === 'number') setTimeout(() => start(), instead);
      else if (instead) start(instead);
    };
    try {
      child = spawn(run.file, run.args, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
    } catch (e) { return neverStarted(e); }
    bridge = child;
    if (child.pid !== undefined) log(`Started media bridge (pid ${child.pid}) via ${run.via}`);
    child.on('error', e => { if (child.pid === undefined) neverStarted(e); else log('Media bridge error:', e.message); });
    child.on('exit', code => {
      if (over) return;
      over = true;
      if (bridge === child) bridge = null;
      const delay = chooser.exited(run, code);
      if (delay !== null) setTimeout(() => start(), delay);
    });
    // Last, so that the restart is in place whatever the helper does with the process.
    if (child.pid !== undefined) started(child);
  }

  return { start, child: () => bridge };
}

module.exports = { findNative, mediaBridgeChooser, mediaBridge };
