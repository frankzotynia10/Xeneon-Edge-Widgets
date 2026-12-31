// Presses a key combo (Discord's Go Live keybind): with edge-native.exe when it's there, else with sendkeys.ps1.
'use strict';
const path = require('path');

// The installer puts the exe in <install root>/edge-native; in a checkout it's where cargo builds it.
function findNative(dir, exists) {
  const home = path.join(dir, '..', '..', 'edge-native');
  return [path.join(home, 'edge-native.exe'), path.join(home, 'target', 'release', 'edge-native.exe')].find(p => exists(p)) || null;
}

// Every option has to be handed in under its own name: a misspelled or forgotten one must not go unnoticed.
// Without `native`, "native": false in config.json would quietly be ignored and the exe used anyway.
function checkOptions(options) {
  const unknown = Object.keys(options).find(k => !['dir', 'native', 'spawn', 'exists', 'log', 'now'].includes(k));
  if (unknown) throw new TypeError(`pressHotkey: unknown option "${unknown}"`);
  if (!('native' in options)) throw new TypeError('pressHotkey: option "native" is missing (hand in config.native, also when it is not set)');
  if (typeof options.dir !== 'string') throw new TypeError('pressHotkey: option "dir" must be a string');
  for (const k of ['spawn', 'exists', 'log']) if (typeof options[k] !== 'function') throw new TypeError(`pressHotkey: option "${k}" must be a function`);
}

// vks: virtual-key codes, modifiers first. Everything that touches the PC is handed in, so tests can fake it:
// spawn (child_process.spawn), exists (is there a file at this path), log, dir (this folder), native (config.native).
function pressHotkey(vks, options) {
  checkOptions(options);   // before anything runs
  const { dir, native, spawn, exists, log, now = Date.now } = options;
  const keys = vks.map(String);

  function run(via, file, args, onNoLaunch) {
    const started = now();
    let child;
    try {
      child = spawn(file, args, { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    } catch (e) {
      if (!onNoLaunch) throw e;
      return onNoLaunch(e);
    }
    let out = '';
    child.stdout.on('data', d => { out += d; });
    child.stderr.on('data', d => { out += d; });
    child.on('error', e => {
      // Without a pid it never started, so nothing was pressed. Any other error comes after the start.
      if (child.pid !== undefined) return log(`Hotkey process error via ${via}:`, e.message);
      const retry = onNoLaunch;
      onNoLaunch = null;
      if (retry) retry(e); else log(`Hotkey failed to launch via ${via}:`, e.message);
    });
    child.on('exit', code => log(`Hotkey sent via ${via} (exit ${code}) in ${now() - started} ms${out.trim() ? ': ' + out.trim() : ''}`));
  }

  const viaScript = () => run('powershell', 'powershell.exe',
    ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(dir, 'sendkeys.ps1'), ...keys]);

  const exe = native === false ? null : findNative(dir, exists);
  if (!exe) return viaScript();
  // Go Live is a toggle, so a second press would undo the first. The script only takes over when the exe
  // never started; a bad exit code, or any error after it started, is logged and left at that.
  run('edge-native', exe, ['sendkeys', ...keys], e => {
    log('Hotkey failed to launch via edge-native, using powershell instead:', e.message);
    try { viaScript(); } catch (e2) { log('Hotkey failed to launch via powershell:', e2.message); }
  });
}

module.exports = { pressHotkey, findNative };
