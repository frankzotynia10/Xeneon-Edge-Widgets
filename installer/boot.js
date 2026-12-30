// Start of the installed app. After an install or update it first brings the working folder up to date
// (see sync.js and setup.ps1), then runs edge-dashboard/main.js from there. A git checkout doesn't use this file.
'use strict';
const { app, dialog } = require('electron');
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');
const { syncFiles, bringYours } = require('./sync');

const HOME = path.join(process.env.LOCALAPPDATA || app.getPath('appData'), 'EdgeDashboard');
const FILES = path.join(process.resourcesPath, 'files');
const MARK = path.join(HOME, 'installed.json');
const LOG = path.join(HOME, 'setup.log');
const LOCK = path.join(HOME, 'setup.lock');

// The same profile as the dashboard run from a checkout, so the widgets keep what they've stored.
app.setPath('userData', path.join(app.getPath('appData'), 'edge-dashboard'));

const log = (...a) => { try { fs.appendFileSync(LOG, `[${new Date().toISOString()}] ${a.join(' ')}\n`); } catch { /* ignore */ } };
function setup(phase, ...args) {
  const r = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File',
    path.join(FILES, 'edge-helper', 'setup.ps1'), '-Phase', phase, '-Root', HOME, ...args],
  { windowsHide: true, encoding: 'utf8', timeout: 120_000 });
  const out = (r.stdout || '').trim();
  log(`setup ${phase}: exit ${r.status}`, out, (r.stderr || '').trim());
  if (r.error || r.status !== 0) throw new Error(`Setup step "${phase}" failed${r.error ? `: ${r.error.message}` : ''}`);
  return out;
}

// One setup at a time: a second start during the first one leaves it to that one.
function takeLock() {
  for (let i = 0; i < 2; i++) {
    try { fs.writeFileSync(LOCK, String(process.pid), { flag: 'wx' }); return true; } catch (e) { if (e.code !== 'EEXIST') throw e; }
    try {
      const pid = Number(fs.readFileSync(LOCK, 'utf8'));
      if (Date.now() - fs.statSync(LOCK).mtimeMs < 10 * 60e3) { process.kill(pid, 0); return false; }
    } catch { /* that process is gone */ }
    fs.rmSync(LOCK, { force: true });
  }
  return false;
}

// Brings the working folder to this version. The mark is written last, so anything that fails is done again next start.
function prepare(mark) {
  log(`Setting up ${app.getVersion()} (was ${mark.version || 'not installed'})`);
  try {
    // Stops the helper; the first time also a dashboard running from a checkout, and says where that is.
    const out = setup('before', ...(mark.version ? [] : ['-First']));
    const old = (/^OLD=(.+)$/m.exec(out) || [])[1];
    if (old) log(`Brought over from ${old}:`, bringYours(old.trim(), HOME).join(', ') || 'nothing');
    const files = syncFiles(FILES, HOME, mark.files);
    setup('after');
    fs.writeFileSync(MARK, JSON.stringify({ version: app.getVersion(), files }));
  } catch (e) {
    // Back to what was running before.
    try { setup('undo', ...(mark.version ? [] : ['-First'])); } catch { /* logged */ }
    throw e;
  }
}

function run(isNew) {
  global.edgeApp = { version: app.getVersion(), isNew, updater: require('./updater') };
  require(path.join(HOME, 'edge-dashboard', 'main.js'));
}
function fail(e) {
  log('Failed:', e.stack);
  dialog.showErrorBox('Edge Dashboard', `It couldn't start. Starting it again tries again.\n\n${e.message}\n\nDetails: ${LOG}`);
  app.exit(1);
}

let mark = {};
try { mark = JSON.parse(fs.readFileSync(MARK, 'utf8')); } catch { /* first run */ }
try {
  if (mark.version === app.getVersion()) run(false);   // main.js itself makes sure only one runs
  else {
    fs.mkdirSync(HOME, { recursive: true });
    if (!takeLock()) app.exit(0);
    else {
      let isNew = false;
      try { prepare(mark); isNew = true; }
      catch (e) { if (!mark.version) throw e; log('Update not finished, running as it is:', e.stack); }
      finally { fs.rmSync(LOCK, { force: true }); }
      run(isNew);
    }
  }
} catch (e) { fail(e); }
