// edge-native.exe, the small native program in ../edge-native: where it is, whether it or a PowerShell script runs
// Apple Music's media bridge and its audio bridge, and keeping those running. Shared by the helpers that use the exe.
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

// The scripts read a match as a regular expression and edge-native reads it as plain names. Only a value that means
// the same to both goes to the exe: names separated by "|", each made of letters, digits, spaces, "-" and "_".
function isPlainNames(match) {
  return typeof match === 'string' && /^[A-Za-z0-9 _-]+(\|[A-Za-z0-9 _-]+)*$/.test(match);
}

// What tells the two bridges apart. Everything else (the rules for choosing, the restarts, the log lines) is the same.
//   own        the options only this bridge takes
//   scriptArgs what the script is started with, after its path
//   exeArgs    what edge-native is started with
//   exeCannot  why these options can't go to the exe (the script then runs them), or null when they can
const BRIDGES = {
  // Now playing: edge-native smtc, or smtc.ps1.
  media: {
    title: 'Media bridge', name: 'media bridge', chooser: 'mediaBridgeChooser', runner: 'mediaBridge', script: 'smtc.ps1', own: ['appMatch'],
    scriptArgs: o => ['-AppMatch', o.appMatch],
    exeArgs: o => ['smtc', '--app-match', o.appMatch],
    exeCannot: o => (isPlainNames(o.appMatch) ? null : `appMatch ${JSON.stringify(o.appMatch)} is not a plain list of names`)
  },
  // Visualizer and volume: edge-native audio, or audio.ps1. The exe takes 1 to 256 bars.
  audio: {
    title: 'Audio bridge', name: 'audio bridge', chooser: 'audioBridgeChooser', runner: 'audioBridge', script: 'audio.ps1', own: ['bands', 'processMatch'],
    scriptArgs: o => ['-Bands', String(o.bands), '-ProcessMatch', o.processMatch],
    exeArgs: o => ['audio', '--bands', String(o.bands), '--process-match', o.processMatch],
    exeCannot: o => {
      if (!isPlainNames(o.processMatch)) return `processMatch ${JSON.stringify(o.processMatch)} is not a plain list of names`;
      if (!(Number.isInteger(o.bands) && o.bands >= 1 && o.bands <= 256)) return `bands ${JSON.stringify(o.bands)} is not a whole number from 1 to 256`;
      return null;
    }
  }
};

// Every option has to be handed in under its own name: a misspelled or forgotten one must not go unnoticed.
// Without `native`, "native": false in config.json would quietly be ignored and the exe used anyway.
function checkOptions(bridge, options) {
  const unknown = Object.keys(options).find(k => !['dir', 'native', ...bridge.own, 'exists', 'log', 'stopping', 'now'].includes(k));
  if (unknown) throw new TypeError(`${bridge.chooser}: unknown option "${unknown}"`);
  for (const k of ['native', ...bridge.own]) if (!(k in options)) throw new TypeError(`${bridge.chooser}: option "${k}" is missing (hand it in, also when it is not set)`);
  if (typeof options.dir !== 'string') throw new TypeError(`${bridge.chooser}: option "dir" must be a string`);
  for (const k of ['exists', 'log', 'stopping']) if (typeof options[k] !== 'function') throw new TypeError(`${bridge.chooser}: option "${k}" must be a function`);
}

// Decides what runs a bridge each time it is started: edge-native.exe when it can, else the bridge's script.
// It starts nothing itself. The helper asks next() what to run, runs it, and reports back how that went:
//   next()                   -> a run { via, file, args } to spawn now, or null while the helper is stopping
//   launchFailed(run, error) -> the run never started: a run to spawn right away in its place, or how many ms to
//                               wait before asking next() again, or null while the helper is stopping
//   exited(run, code)        -> the run stopped: how many ms to wait before asking next() again, or null
// Everything that touches the PC is handed in, so tests can fake it: dir (the helper's folder), native
// (config.native), the bridge's own options, exists (is there a file at this path), log, stopping (is the helper
// shutting down).
function bridgeChooser(bridge, options) {
  checkOptions(bridge, options);
  const { dir, native, exists, log, stopping, now = Date.now } = options;
  let scriptOnly = native === false;  // once true, it stays true until the helper restarts
  let shortRuns = 0;

  // Exactly what the helper ran before there was an exe.
  const script = () => ({
    via: 'powershell', file: 'powershell.exe',
    args: ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(dir, bridge.script), ...bridge.scriptArgs(options)],
    startedAt: now()
  });

  function next() {
    if (stopping()) return null;
    const cannot = scriptOnly ? null : bridge.exeCannot(options);
    if (cannot) {
      scriptOnly = true;
      log(`${bridge.title}: ${cannot}, so PowerShell (${bridge.script}) runs it instead of edge-native`);
    }
    // Looked for at every start, so an exe that gets built or installed later is picked up.
    const exe = scriptOnly ? null : findNative(dir, exists);
    if (!exe) return script();
    return { via: 'edge-native', file: exe, args: bridge.exeArgs(options), startedAt: now() };
  }

  function launchFailed(run, error) {
    if (run.via !== 'edge-native') {
      if (stopping()) {
        log(`${bridge.title} failed to launch via ${run.via}:`, error.message);
        return null;
      }
      // There is nothing else to run it with. One line per try, so two a minute at most.
      log(`${bridge.title} failed to launch via ${run.via}, trying again in ${RELAUNCH_MS / 1000}s:`, error.message);
      return RELAUNCH_MS;
    }
    scriptOnly = true;
    if (stopping()) {
      log(`${bridge.title} failed to launch via edge-native:`, error.message);
      return null;
    }
    log(`${bridge.title} failed to launch via edge-native, using powershell instead:`, error.message);
    return script();
  }

  function exited(run, code) {
    if (stopping()) return null;
    log(`${bridge.title} exited (code ${code}), restarting in ${RESTART_MS / 1000}s`);
    // Only the exe is counted, and only until it has lost its place: the script is restarted for as long as it takes.
    if (run.via === 'edge-native' && !scriptOnly) {
      shortRuns = now() - run.startedAt < SHORT_RUN_MS ? shortRuns + 1 : 0;
      if (shortRuns >= SHORT_RUNS) {
        scriptOnly = true;
        log(`${bridge.title}: edge-native stopped within ${SHORT_RUN_MS / 1000}s of starting, ${SHORT_RUNS} times in a row. PowerShell (${bridge.script}) runs it from here on, until the helper restarts`);
      }
    }
    return RESTART_MS;
  }

  return { next, launchFailed, exited };
}

// A line written to a process that has just stopped fails (write EPIPE) a moment before Node reports the exit, while
// stdin still says it is writable. Node throws an error on a stream nobody listens to, and that would end the whole
// helper. So this listens: the line is lost, as it would be a moment later anyway, and the exit that follows is
// handled as ever. `lost` is called with the first such error of the process, for one line in the log; any more of
// them are dropped quietly.
function dropFailedWrites(child, lost) {
  if (!child.stdin) return;   // a process that could not be started may come without one
  let told = false;
  child.stdin.on('error', e => {
    if (told) return;
    told = true;
    lost(e);
  });
}

// Keeps a bridge running: starts what the chooser says, and starts it again when it stops or could not be
// launched. Takes the chooser's options, and what does the running, handed in so tests can fake that too:
//   spawn      child_process.spawn
//   setTimeout the timer a restart waits on
//   started    called with every child process that started, for the helper to read its output
// Returns { start, child }: start() is called once by the helper, child() is the bridge's process or null.
// There is never more than one of a bridge, and unless the helper is stopping there is always one running or on its way.
function runBridge(bridge, options) {
  const { spawn, setTimeout, started, ...rest } = options;
  for (const [k, v] of Object.entries({ spawn, setTimeout, started })) if (typeof v !== 'function') throw new TypeError(`${bridge.runner}: option "${k}" must be a function`);
  const chooser = bridgeChooser(bridge, rest);
  const { log } = rest;
  let current = null;

  function start(run = chooser.next()) {
    if (!run) return;   // the helper is stopping
    let child, over = false;
    // Without a pid it never started. The exe is then replaced by the script right away, and the script is tried again later.
    const neverStarted = e => {
      if (over) return;
      over = true;
      if (current === child) current = null;
      const instead = chooser.launchFailed(run, e);
      if (typeof instead === 'number') setTimeout(() => start(), instead);
      else if (instead) start(instead);
    };
    try {
      child = spawn(run.file, run.args, { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
    } catch (e) { return neverStarted(e); }
    current = child;
    // Before anything can be written to it.
    dropFailedWrites(child, e => log(`${bridge.title}: a line written to it was lost:`, e.message));
    if (child.pid !== undefined) log(`Started ${bridge.name} (pid ${child.pid}) via ${run.via}`);
    child.on('error', e => { if (child.pid === undefined) neverStarted(e); else log(`${bridge.title} error:`, e.message); });
    child.on('exit', code => {
      if (over) return;
      over = true;
      if (current === child) current = null;
      const delay = chooser.exited(run, code);
      if (delay !== null) setTimeout(() => start(), delay);
    });
    // Last, so that the restart is in place whatever the helper does with the process.
    if (child.pid !== undefined) started(child);
  }

  return { start, child: () => current };
}

// The media bridge takes appMatch: the names to look for in a player's Windows media app ID.
const mediaBridgeChooser = options => bridgeChooser(BRIDGES.media, options);
const mediaBridge = options => runBridge(BRIDGES.media, options);
// The audio bridge takes bands (how many bars) and processMatch (the names to look for in a player's process name).
const audioBridgeChooser = options => bridgeChooser(BRIDGES.audio, options);
const audioBridge = options => runBridge(BRIDGES.audio, options);

module.exports = { findNative, mediaBridgeChooser, mediaBridge, audioBridgeChooser, audioBridge, dropFailedWrites };
