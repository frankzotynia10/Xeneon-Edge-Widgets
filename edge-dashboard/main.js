// Edge dashboard: shows our widgets full-screen on the Xeneon Edge without iCUE.
//   npx electron .          on the Edge (borderless, always on top, never takes focus)
//   npx electron . --dev    a framed 1280x360 preview window on the main screen
// A tray icon has the controls; everything that happens goes to dashboard.log.
'use strict';
const { app, BrowserWindow, Menu, Tray, globalShortcut, screen, shell, nativeImage } = require('electron');
const fs = require('fs');
const path = require('path');
const { spawn, execFile } = require('child_process');
const server = require('./server');

const DEV = process.argv.includes('--dev');
const INSTALLED = global.edgeApp || null;   // set by installer/boot.js: { version, isNew, updater }
const EDGE = { width: 2560, height: 720 };
const LAYOUT = path.join(__dirname, 'layout.json');
// Your layout.json, or the example until the server has made yours (first run).
const layoutCfg = () => readJson(LAYOUT, null) || readJson(path.join(__dirname, 'layout.example.json'), {});
const PREFS = path.join(__dirname, 'prefs.json');
const LOG = path.join(__dirname, 'dashboard.log');

// ---------- log (dashboard.log, rotated to dashboard.log.old at 1 MB) ----------
function log(...parts) {
  const line = `[${new Date().toISOString()}] ${parts.map(p => (p instanceof Error ? p.stack : String(p))).join(' ')}\n`;
  try {
    if (fs.existsSync(LOG) && fs.statSync(LOG).size > 1024 * 1024) fs.renameSync(LOG, LOG + '.old');
    fs.appendFileSync(LOG, line);
  } catch { /* never let logging break the dashboard */ }
  process.stdout.write(line);
}
process.on('uncaughtException', e => log('Uncaught error:', e));
process.on('unhandledRejection', e => log('Unhandled rejection:', e));

if (!app.requestSingleInstanceLock()) { app.quit(); process.exit(0); }

const { readJson } = require('./json-file');   // prefs.json as deck.js reads it: also when it was saved with a byte order mark
const prefs = () => ({ mouseLock: layoutCfg().mouseLock !== false, ...readJson(PREFS, {}) });
function setPref(key, value) { const p = readJson(PREFS, {}); p[key] = value; fs.writeFileSync(PREFS, JSON.stringify(p, null, 2) + '\n'); }

// The Edge is the display whose physical resolution is 2560x720.
function findEdge() {
  if (process.env.EDGE_DISPLAY === 'primary') return screen.getPrimaryDisplay();   // for testing without an Edge
  return screen.getAllDisplays().find(d =>
    Math.round(d.size.width * d.scaleFactor) === EDGE.width && Math.round(d.size.height * d.scaleFactor) === EDGE.height);
}

let url = null, win = null, status = 'Starting';
function setStatus(s) { if (s !== status) { status = s; log('Status:', s); } updateTray(); }

// ---------- the dashboard window ----------
let waiting = null;
function createWindow() {
  const edge = DEV ? null : findEdge();
  if (!DEV && !edge) {
    setStatus('Edge not found, waiting');
    clearTimeout(waiting); waiting = setTimeout(createWindow, 5000);
    return;
  }
  win = new BrowserWindow(DEV
    ? { width: 1280, height: 360, useContentSize: true, title: 'Edge dashboard (preview)', backgroundColor: '#000000' }
    // thickFrame: false drops Windows' invisible 8 px resize border, which otherwise grows the
    // window to 2576x728 and leaves a sliver of desktop showing at the top of the Edge.
    // type 'toolbar' makes it a tool window, which Windows never puts on the taskbar or in Alt+Tab. skipTaskbar alone
    // is only a request: Windows forgets it when Explorer restarts or the displays change, and the icon came back.
    // The catch: Windows only moves the taskbar out of the way for normal full-screen windows, so keepOnTop() does it.
    : { ...edge.bounds, type: 'toolbar', frame: false, thickFrame: false, resizable: false, movable: false, alwaysOnTop: true, skipTaskbar: true,
        focusable: false, fullscreenable: false, backgroundColor: '#000000', title: 'Edge dashboard' });
  win.setMenuBarVisibility(false);
  if (!DEV) { win.setAlwaysOnTop(true, 'screen-saver'); win.setBounds(edge.bounds); }
  win.loadURL(url);
  win.webContents.on('did-fail-load', (e, code, desc, u) => log(`Page failed to load (${code} ${desc}): ${u}`));
  win.on('closed', () => { win = null; if (DEV && !quitting) app.quit(); });
  setStatus(DEV ? 'Preview window (dev mode)' : `On the Edge at ${edge.bounds.x},${edge.bounds.y}`);
}

// Stay in front of the taskbar, which is always-on-top too and puts itself first when it's used or Explorer restarts.
// moveTop() doesn't take the focus. It would show a hidden window, so skip it while the Edge is unplugged.
function keepOnTop() { if (win && !win.isDestroyed() && win.isVisible()) win.moveTop(); }

// Re-pin after the Edge is unplugged/replugged or Windows rearranges displays.
function repin(reason) {
  if (DEV) { if (win) win.show(); return; }
  const edge = findEdge();
  if (!edge) { if (win) win.hide(); setStatus('Edge not found, waiting'); return; }
  if (!win) return createWindow();
  win.setBounds(edge.bounds); win.showInactive(); win.setSkipTaskbar(true);
  if (reason) log(`Re-pinned to the Edge (${reason})`);
  setStatus(`On the Edge at ${edge.bounds.x},${edge.bounds.y}`);
}

// ---------- mouse lock (mouse-lock.ps1): keeps the mouse off the Edge, touch still works ----------
let lockProc = null, quitting = false, lockRestart = null;
function startMouseLock() {
  if (DEV || lockProc || !prefs().mouseLock) return;
  const s = layoutCfg().screen || EDGE;
  lockProc = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(__dirname, 'mouse-lock.ps1'),
    '-Width', String(s.width), '-Height', String(s.height)], { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
  log('Mouse lock started');
  lockProc.stdout.on('data', d => String(d).trim().split(/\r?\n/).forEach(l => l && log('Mouse lock:', l)));
  lockProc.stderr.on('data', d => log('Mouse lock error:', String(d).trim()));
  lockProc.on('exit', code => {
    lockProc = null; updateTray();
    if (quitting || !prefs().mouseLock) return;
    log(`Mouse lock exited (${code}), restarting in 3 s`);
    lockRestart = setTimeout(startMouseLock, 3000);
  });
  updateTray();
}
function stopMouseLock() { clearTimeout(lockRestart); if (lockProc) { lockProc.kill(); log('Mouse lock stopped'); } }

// ---------- settings window (main screen, where there's a mouse and keyboard) ----------
let settingsWin = null;
function openSettings() {
  if (settingsWin) { settingsWin.show(); settingsWin.focus(); return; }
  const wa = screen.getPrimaryDisplay().workArea;
  // Wide enough for the Layout page's 870 px screen preview next to the 220 px sidebar, without scrolling sideways.
  const w = Math.min(1300, wa.width), h = Math.min(880, wa.height);
  settingsWin = new BrowserWindow({ x: wa.x + Math.round((wa.width - w) / 2), y: wa.y + Math.round((wa.height - h) / 2), width: w, height: h,
    title: 'Edge widget settings', backgroundColor: '#0f1012', autoHideMenuBar: true, icon: path.join(__dirname, 'resources', 'tray.png') });
  settingsWin.loadURL(url + 'settings');
  settingsWin.on('closed', () => { settingsWin = null; });
}

// ---------- page hotkeys (Alt+Left / Alt+Right by default, like iCUE) ----------
// Global, so they work from any app. Like iCUE's, they take those keys from other apps
// (Alt+Left is Back in browsers); change them with "pageKeys" in layout.json.
function registerPageKeys() {
  const keys = { previous: 'Alt+Left', next: 'Alt+Right', ...(layoutCfg().pageKeys || {}) };
  for (const [name, accel] of Object.entries(keys)) {
    if (!accel) continue;
    const step = name === 'previous' ? -1 : 1;
    let ok = false;
    try { ok = globalShortcut.register(accel, () => server.broadcast('page', { step })); } catch (e) { log(`Bad page key "${accel}":`, e.message); }
    log(ok ? `Page key ${accel} -> ${name} page` : `Couldn't register ${accel} (another app, maybe iCUE, has it)`);
  }
}

// ---------- start at login ----------
// A Task Scheduler task ("Edge Dashboard", see login-task.ps1) that runs when you sign in. It used to be a
// Startup-list entry, but Windows starts those one at a time and the dashboard waited ~2 minutes behind
// OneDrive and Docker Desktop, so the Edge showed only the wallpaper.
const LOGIN_TASK = 'Edge Dashboard';
// The old Startup-list entries (named and Electron's default name).
const oldLoginItems = () => ['Edge Dashboard', 'electron.app.Electron'].map(name => ({ path: process.execPath, args: [app.getAppPath()], name }));
let loginOn = false;   // what the tray shows; read from Task Scheduler at start and after each change
function readLoginTask() {
  return new Promise(done => execFile('schtasks.exe', ['/Query', '/TN', LOGIN_TASK], { windowsHide: true },
    err => { loginOn = !err; done(loginOn); }));
}
const startsAtLogin = () => loginOn;
function loginTask(on) {
  const args = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(__dirname, 'login-task.ps1'),
    ...(on ? ['-On', '-Exe', process.execPath, ...(INSTALLED ? [] : ['-AppDir', app.getAppPath()])] : ['-Off'])];
  return new Promise(done => execFile('powershell.exe', args, { windowsHide: true }, (err, out, errOut) => {
    if (err) log(`Start at login: couldn't ${on ? 'add' : 'remove'} the task:`, (errOut || err.message).trim());
    done(!err);
  }));
}
async function setStartAtLogin(on) {
  if (await loginTask(on)) log(`Start at login ${on ? 'on' : 'off'}`);
  // Drop the old Startup-list entries (Electron's setLoginItemSettings doesn't remove them reliably).
  await Promise.all(oldLoginItems().map(({ name }) => new Promise(done => execFile('reg.exe',
    ['delete', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run', '/v', name, '/f'], { windowsHide: true }, () => done()))));
  await readLoginTask(); updateTray();
}
// Move an old Startup-list entry over to the task.
async function migrateLogin() {
  if (await readLoginTask()) {
    // After an install, the task may still start a git checkout.
    if (INSTALLED && INSTALLED.isNew) await setStartAtLogin(true);
    return;
  }
  // Read the registry directly: Electron's getLoginItemSettings doesn't reliably see these entries.
  const found = await Promise.all(oldLoginItems().map(({ name }) => new Promise(done => execFile('reg.exe',
    ['query', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run', '/v', name], { windowsHide: true }, err => done(!err)))));
  if (found.some(Boolean)) await setStartAtLogin(true);
}

// ---------- updates (the installed app only; a git checkout updates with git) ----------
const updateState = () => (INSTALLED ? { supported: true, current: INSTALLED.version, ...INSTALLED.updater.state() } : { supported: false });
function updateAction() {
  if (!INSTALLED) return;
  if (updateState().status !== 'available') { INSTALLED.updater.check(); return; }
  // Put any red mute light back first, as Quit does.
  INSTALLED.updater.install(async () => { restoredLights = true; await Promise.race([server.muteLights.stop(), new Promise(r => setTimeout(r, 3000))]).catch(() => {}); },
    () => { restoredLights = false; });
}
function updateLabel({ status, version, percent, error }) {
  if (status === 'available') return error ? `Update failed, try again (${version})` : `⬆ Update available (${version})`;
  return { checking: 'Checking for updates…', downloading: `Downloading update… ${percent}%`, installing: 'Installing update…',
    current: 'Up to date. Check again', failed: "Couldn't check for updates. Try again" }[status] || 'Check for updates';
}

// ---------- tray ----------
let tray = null;
function updateTray() {
  if (!tray) return;
  const p = prefs();
  tray.setToolTip(`Edge dashboard: ${status}`);
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: status, enabled: false },
    { label: DEV ? 'Mouse lock: off in dev mode' : `Mouse lock: ${lockProc ? 'on' : 'off'}`, enabled: false },
    { type: 'separator' },
    { label: DEV ? 'Show window' : 'Show on Edge', click: () => repin('tray') },
    { label: 'Settings…', click: openSettings },
    { label: 'Reload widgets', click: () => { log('Reloading widgets (tray)'); if (win) win.webContents.reloadIgnoringCache(); } },
    { type: 'separator' },
    { label: 'Mouse lock', type: 'checkbox', checked: p.mouseLock, enabled: !DEV,
      click: m => { setPref('mouseLock', m.checked); if (m.checked) startMouseLock(); else stopMouseLock(); updateTray(); } },
    { label: 'Start at login', type: 'checkbox', checked: startsAtLogin(), click: m => setStartAtLogin(m.checked) },
    { label: 'Open log', click: () => shell.openPath(LOG) },
    ...(INSTALLED ? [{ type: 'separator' }, { label: `Version ${INSTALLED.version}`, enabled: false },
      { label: updateLabel(updateState()), enabled: !['checking', 'downloading', 'installing'].includes(updateState().status), click: updateAction }] : []),
    { type: 'separator' },
    { label: 'Quit', click: () => { log('Quit (tray)'); app.quit(); } },
  ]));
}

app.whenReady().then(async () => {
  log(`Edge dashboard starting${DEV ? ' (dev mode)' : ''}`);
  migrateLogin().then(() => log(`Start at login: ${startsAtLogin() ? 'on' : 'off'}`));
  try { ({ url } = await server.start({ log })); }
  catch (e) { log('Could not start the local server (is another copy running?):', e); app.quit(); return; }

  tray = new Tray(nativeImage.createFromPath(path.join(__dirname, 'resources', 'tray.png')));
  tray.on('click', () => tray.popUpContextMenu());
  updateTray();

  server.events.on('open-settings', openSettings);
  server.events.on('update', updateAction);
  server.setUpdateState(() => ({ ...updateState(), label: INSTALLED ? updateLabel(updateState()) : '' }));
  if (INSTALLED) INSTALLED.updater.start({ log, onChange: () => { updateTray(); server.broadcast('update', {}); } });
  createWindow();
  startMouseLock();
  registerPageKeys();

  if (!DEV) setInterval(keepOnTop, 500);
  screen.on('display-added', () => repin('display added'));
  screen.on('display-removed', () => repin('display removed'));
  screen.on('display-metrics-changed', () => repin('display changed'));
});

app.on('render-process-gone', (e, wc, d) => log(`A page crashed (${d.reason}, exit ${d.exitCode}): ${wc.getURL()}`));
app.on('child-process-gone', (e, d) => { if (d.reason !== 'clean-exit') log(`Electron ${d.type} process gone: ${d.reason}`); });
app.on('second-instance', () => { log('Second copy started; showing this one'); repin('second copy'); });
app.on('before-quit', e => {
  quitting = true; stopMouseLock();
  // Put any red mute light back before exiting (once; give it 3 s at most).
  if (!restoredLights) { restoredLights = true; e.preventDefault(); Promise.race([server.muteLights.stop(), new Promise(r => setTimeout(r, 3000))]).finally(() => app.quit()); }
});
let restoredLights = false;
app.on('will-quit', () => globalShortcut.unregisterAll());
// The tray keeps the app running when windows close; Quit is in the tray menu.
app.on('window-all-closed', () => { if (DEV) app.quit(); });
