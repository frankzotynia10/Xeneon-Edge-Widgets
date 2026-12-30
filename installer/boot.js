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

// The same profile as the dashboard run from a checkout, so the widgets keep what they've stored.
app.setPath('userData', path.join(app.getPath('appData'), 'edge-dashboard'));

const log = (...a) => { try { fs.appendFileSync(LOG, `[${new Date().toISOString()}] ${a.join(' ')}\n`); } catch { /* ignore */ } };
function setup(phase, old = '') {
  const r = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File',
    path.join(FILES, 'edge-helper', 'setup.ps1'), '-Phase', phase, '-Root', HOME, ...(old ? ['-Old', old] : [])],
  { windowsHide: true, encoding: 'utf8', timeout: 120_000 });
  const out = (r.stdout || '').trim();
  log(`setup ${phase}: exit ${r.status}`, out, (r.stderr || '').trim(), r.error ? r.error.message : '');
  return out;
}

function prepare() {
  let mark = {};
  try { mark = JSON.parse(fs.readFileSync(MARK, 'utf8')); } catch { /* first run */ }
  if (mark.version === app.getVersion()) return false;
  fs.mkdirSync(HOME, { recursive: true });
  log(`Setting up ${app.getVersion()} (was ${mark.version || 'not installed'})`);
  // Stops the helper, and a dashboard still running from a checkout; says where that checkout is.
  const old = (/^OLD=(.+)$/m.exec(setup('before')) || [])[1];
  // Your files first: should anything after this fail, the next start tries again and finds them in place.
  if (old && !mark.version) log(`Brought over from ${old}:`, bringYours(old.trim(), HOME).join(', ') || 'nothing');
  const files = syncFiles(FILES, HOME, mark.files);
  setup('after', old && old.trim());
  fs.writeFileSync(MARK, JSON.stringify({ version: app.getVersion(), files }));
  return true;
}

if (!app.requestSingleInstanceLock() && fs.existsSync(MARK)) {
  // Already running: that copy shows itself. (On the very first start it may be a checkout's, which setup stops.)
  app.quit();
} else {
  let isNew = false;
  try { isNew = prepare(); } catch (e) { log('Setup failed:', e.stack); }
  global.edgeApp = { version: app.getVersion(), isNew, updater: require('./updater') };
  try { require(path.join(HOME, 'edge-dashboard', 'main.js')); }
  catch (e) { log('Could not start:', e.stack); dialog.showErrorBox('Edge Dashboard', `It couldn't start.\n\n${e.message}\n\nDetails: ${LOG}`); app.exit(1); }
}
