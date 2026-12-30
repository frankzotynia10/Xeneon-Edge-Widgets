// Updates from the repo's GitHub releases. It only looks by itself; downloading and installing wait for a click.
'use strict';
const EVERY = 4 * 3600e3;

let updater, onChange = () => {}, log = () => {}, undoQuit = () => {};
let state = { status: 'idle', version: null, percent: 0, error: null };
const set = s => { state = { ...state, ...s }; onChange(state); };

function start(opts) {
  ({ onChange, log } = opts);
  updater = require('electron-updater').autoUpdater;
  updater.autoDownload = false;
  updater.autoInstallOnAppQuit = false;
  updater.logger = null;
  // For testing an update without a release.
  if (process.env.EDGE_UPDATE_URL) updater.setFeedURL({ provider: 'generic', url: process.env.EDGE_UPDATE_URL });
  updater.on('download-progress', p => { const percent = Math.round(p.percent); if (percent !== state.percent) set({ percent }); });
  updater.on('error', e => {
    log('Update:', e.message);
    // The installer didn't start (e.g. antivirus took it): this comes here instead of being thrown.
    if (state.status === 'installing') { set({ status: 'available', error: short(e) }); undoQuit(); }
  });
  setTimeout(check, 30_000);
  setInterval(check, EVERY);
}

const short = e => String(e.message).split('\n')[0].slice(0, 200);

async function check() {
  if (['checking', 'downloading', 'installing'].includes(state.status)) return state;
  set({ status: 'checking', error: null });
  try {
    const r = await updater.checkForUpdates();
    if (r && r.isUpdateAvailable) { log(`Update available: ${r.updateInfo.version}`); set({ status: 'available', version: r.updateInfo.version }); }
    else set({ status: 'current', version: null });
  } catch (e) { set({ status: 'failed', error: short(e) }); }
  return state;
}

// `beforeQuit` finishes what the app has to do before it closes; `afterFailure` takes that back if it stays open.
async function install(beforeQuit, afterFailure) {
  if (state.status !== 'available') return;
  try {
    set({ status: 'downloading', percent: 0, error: null });
    await updater.downloadUpdate();
    set({ status: 'installing' });
    log(`Installing ${state.version}`);
    undoQuit = afterFailure;
    await beforeQuit();
    updater.quitAndInstall(true, true);   // no wizard, start again afterwards
  } catch (e) { set({ status: 'available', error: short(e) }); }
}

module.exports = { start, check, install, state: () => state };
