'use strict';
// helper/index.js itself: its own text runs here with a web server, widgets, a Teams and processes that are made up.
// No port is opened and nothing is started. Its files (config.json, helper.log) are in a folder of their own.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { EventEmitter } = require('node:events');
const { fakes, epipe } = require('./fakes');

const HELPER = path.resolve(__dirname, '..', 'helper');
const INDEX = fs.readFileSync(path.join(HELPER, 'index.js'), 'utf8');
const folders = [];
test.after(() => { for (const dir of folders) fs.rmSync(dir, { recursive: true, force: true }); });

// Runs index.js as the combined helper does. `config`: what is in config.json. `exe`: whether edge-native.exe is there.
// `launch`: how starting the exe goes (fakes.js).
function helper({ config, exe = true, launch = 'ok' } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-teams-'));
  folders.push(root);
  const dir = path.join(root, 'teams-edge', 'helper'), exeFile = path.join(root, 'edge-native', 'edge-native.exe');
  for (const d of [dir, path.dirname(exeFile)]) fs.mkdirSync(d, { recursive: true });
  if (exe) fs.writeFileSync(exeFile, '');
  if (config !== undefined) fs.writeFileSync(path.join(dir, 'config.json'), config);

  const k = Object.assign(fakes(), { dir, exeFile, exe: launch, servers: [], teams: [], calendar: { stopped: false } });
  // Teams' own API: a connection that is tried and, unless a test opens it, never made.
  class WebSocket extends EventEmitter {
    constructor(url) { super(); Object.assign(this, { url, readyState: 0, sent: [] }); k.teams.push(this); }
    send(text) { this.sent.push(JSON.parse(text)); }
    close() { this.readyState = 3; }
  }
  WebSocket.WebSocketServer = class extends EventEmitter { constructor() { super(); this.clients = new Set(); k.wss = this; } };
  const graph = { start() {}, stop() { k.calendar.stopped = true; }, publicState: () => null };
  const modules = {
    ws: WebSocket, './graph': graph, child_process: { spawn: k.spawn },
    http: { createServer: handler => { const s = Object.assign(new EventEmitter(), { handler, listen: (port, host) => { s.at = `${host}:${port}`; } }); k.servers.push(s); return s; } }
  };
  const load = Object.assign(name => modules[name] || require(name.startsWith('.') ? path.join(HELPER, name) : name), { main: {} });
  const module_ = { exports: {} };
  const names = { require: load, module: module_, __dirname: dir, process: { on() { throw new Error('hosted: the combined helper does this'); } }, setTimeout: k.setTimeout, clearTimeout() {} };
  new Function(...Object.keys(names), INDEX)(...Object.values(names));
  k.stop = module_.exports.stop;
  k.log = () => fs.readFileSync(path.join(dir, 'helper.log'), 'utf8').split('\n').filter(Boolean).map(l => l.replace(/^\[[^\]]*\] /, ''));
  // A widget that connects. `ws.state()` is the last state it was sent.
  k.widget = () => {
    const ws = Object.assign(new EventEmitter(), { readyState: 1, got: [], send: text => ws.got.push(JSON.parse(text)) });
    k.wss.clients.add(ws);
    k.wss.emit('connection', ws, { headers: {} });
    ws.says = m => ws.emit('message', JSON.stringify(m));
    ws.state = () => ws.got.at(-1).state;
    return ws;
  };
  return k;
}

// What a bridge says of a meeting, as teams-uia.ps1 and edge-native teams write it.
const MEETING = { type: 'meeting', inMeeting: true, title: 'Weekly sync', isMuted: true, isVideoOn: false, isHandRaised: true, isSharing: false, hasUnreadMessages: true,
  canToggleMute: true, canToggleVideo: true, canToggleHand: true, canReact: true, canToggleChat: true, canToggleShareTray: false, canLeave: true,
  raw: { mic: 'Unmute mic (Ctrl+Shift+M)', cam: 'Turn camera on (Ctrl+Shift+O)', hand: 'Lower hand', share: 'Share (Ctrl+Shift+E)', chat: 'Chat (1 unread)' } };
const NO_MEETING = { type: 'meeting', inMeeting: false };
const scriptArgs = k => ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(k.dir, 'teams-uia.ps1')];

test('the helper starts its bridge on the exe, and on the script without one or with "native": false in config.json', () => {
  for (const config of [undefined, '{}', '{ "native": true }', '{ "port": 6793 }']) {
    const k = helper({ config });
    assert.deepEqual(k.spawned.map(c => [c.file, c.args, c.options]), [[k.exeFile, ['teams'], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]], config);
    // The line CI looks for in the installed helper's log (installer/smoke-test.ps1).
    assert.deepEqual(k.log(), ['Started Teams bridge (pid 8000) via edge-native']);
    assert.deepEqual(k.servers.map(s => s.at), ['127.0.0.1:6793', '::1:6793']);
  }
  for (const options of [{ exe: false }, { config: '{ "native": false }' }, { config: '\uFEFF{\r\n  "native": false\r\n}\r\n' }]) {
    const k = helper(options);
    assert.deepEqual(k.spawned.map(c => [c.file, c.args, c.options]), [['powershell.exe', scriptArgs(k), { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }]]);
    assert.deepEqual(k.log(), ['Started Teams bridge (pid 8000) via powershell']);
  }
});

test('a config.json that can\'t be read counts for nothing, and the exe runs', () => {
  const k = helper({ config: '{ "native": fal' });
  assert.equal(k.spawned[0].file, k.exeFile);
  assert.deepEqual(k.servers.map(s => s.at), ['127.0.0.1:6793', '::1:6793']);
});

test('what the bridge says of the meeting is what the widget shows, whichever bridge it is', async () => {
  for (const options of [{}, { exe: false }]) {
    const k = helper(options), ws = k.widget(), [child] = k.spawned;
    assert.deepEqual([ws.state().status, ws.state().source, ws.state().meeting.isInMeeting], ['waiting', 'none', false]);

    // The script ends its lines with a carriage return and a line feed, the exe with a line feed.
    child.stdout.write(JSON.stringify(MEETING) + (child.kind === 'script' ? '\r\n' : '\n'));
    await k.settle();
    const { status, source, title, meeting, perms } = ws.state();
    assert.deepEqual([status, source, title], ['connected', 'uia', 'Weekly sync']);
    assert.deepEqual(meeting, { isInMeeting: true, isMuted: true, isVideoOn: false, isHandRaised: true, isBackgroundBlurred: false, isSharing: false, isRecordingOn: false, hasUnreadMessages: true });
    assert.deepEqual(perms, { canToggleMute: true, canToggleVideo: true, canToggleHand: true, canToggleBlur: false, canLeave: true, canReact: true, canToggleShareTray: false,
      canToggleChat: true, canStopSharing: false, canPair: false });

    // Sharing can be stopped while the share button can be pressed.
    await k.says(child, { ...MEETING, title: '', isSharing: true, canToggleShareTray: true });
    assert.deepEqual([ws.state().title, ws.state().meeting.isSharing, ws.state().perms.canStopSharing], ['', true, true]);

    await k.says(child, NO_MEETING);
    assert.deepEqual([ws.state().status, ws.state().source, ws.state().title, ws.state().meeting.isInMeeting, ws.state().perms.canLeave], ['waiting', 'none', '', false, false]);
    assert.deepEqual(k.log().slice(2), ['Meeting window found: Weekly sync', 'Meeting window closed']);
  }
});

test('the bridge\'s own lines go to the log, and what is no line of its is left out', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  const sent = ws.got.length;
  await k.says(child, { type: 'log', msg: 'Teams UI Automation bridge started' }, 'not JSON', '', '{"type":"other"}', '7', { type: 'log', msg: 'no \'hand\' button in the meeting window' });
  await k.complains(child, '  something on stderr  ');
  await k.complains(child, '   ');
  assert.deepEqual(k.log().slice(2), ['uia: Teams UI Automation bridge started', 'uia: no \'hand\' button in the meeting window', 'uia stderr: something on stderr']);
  assert.equal(ws.got.length, sent);
});

test('in a meeting that the bridge found, the widget\'s buttons become the bridge\'s commands', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  await k.says(child, MEETING);
  for (const action of ['toggleMute', 'toggleVideo', 'toggleHand', 'toggleChat', 'toggleShareTray', 'stopSharing', 'leave']) ws.says({ action });
  for (const type of ['like', 'love', 'applause', 'wow', 'laugh']) ws.says({ action: 'react', type });
  // None of these is a command.
  for (const m of [{ action: 'react', type: 'like\nleave' }, { action: 'react', type: 'fire' }, { action: 'react' }, { action: 'toggleBlur' }, { action: 'leave\nmute' }, {}]) ws.says(m);
  ws.emit('message', 'not JSON');
  assert.deepEqual(child.lines, ['mute', 'video', 'hand', 'chat', 'share', 'share', 'leave', 'react like', 'react love', 'react applause', 'react wow', 'react laugh']);
  assert.deepEqual(k.log().slice(3, 6), ['Action (uia): mute', 'Action (uia): video', 'Action (uia): hand']);
  assert.equal(k.log().length, 3 + 12);
});

test('without a meeting from the bridge nothing is sent to it', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  ws.says({ action: 'toggleMute' });
  await k.says(child, MEETING, NO_MEETING);
  ws.says({ action: 'leave' });
  ws.says({ action: 'react', type: 'like' });
  assert.deepEqual(child.lines, []);
  // They were for Teams' own API, which is not there.
  assert.deepEqual(k.log().filter(l => l.startsWith('Can\'t')), ['Can\'t toggle-mute: Teams API not connected (are you in a meeting?)',
    'Can\'t leave-call: Teams API not connected (are you in a meeting?)', 'Can\'t send-reaction: Teams API not connected (are you in a meeting?)']);
});

test('while Teams\' own API is there, it is asked and shown, not the bridge', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned, [api] = k.teams;
  await k.says(child, MEETING);
  api.readyState = 1;
  api.emit('open');
  assert.equal(ws.state().source, 'api');
  api.emit('message', JSON.stringify({ meetingUpdate: { meetingState: { isInMeeting: true, isMuted: false } } }));
  await k.says(child, { ...MEETING, title: 'Another one' });
  assert.deepEqual([ws.state().source, ws.state().meeting.isMuted], ['api', false]);
  ws.says({ action: 'toggleMute' });
  assert.deepEqual(child.lines, []);
  assert.deepEqual(api.sent.at(-1).action, 'toggle-mute');
  // The API is gone: what the bridge last said is shown again, and the buttons are the bridge's.
  api.readyState = 3;
  api.emit('close', 1006);
  assert.deepEqual([ws.state().source, ws.state().title, ws.state().meeting.isMuted], ['uia', 'Another one', true]);
  ws.says({ action: 'toggleMute' });
  assert.deepEqual(child.lines, ['mute']);
});

test('a bridge that stops is started again after 3 seconds, and the next one is listened to', async () => {
  for (const options of [{}, { exe: false }]) {
    const k = helper(options), ws = k.widget(), [child] = k.spawned;
    await k.says(child, MEETING);
    k.ends(child, 1);
    assert.equal(k.log().at(-1), 'Teams bridge exited (code 1), restarting in 3s');
    // Until there is another one, the meeting stays as it was last said, and a button press is lost with a line in the log.
    assert.equal(ws.state().source, 'uia');
    ws.says({ action: 'toggleMute' });
    assert.equal(k.log().at(-1), 'Can\'t mute: UI Automation bridge not running');
    assert.equal(k.spawned.length, 1);

    k.tick(3000);
    const next = k.spawned[1];
    assert.deepEqual([k.spawned.length, next.file, next.args], [2, child.file, child.args]);
    assert.equal(k.log().at(-1), `Started Teams bridge (pid 8001) via ${options.exe === false ? 'powershell' : 'edge-native'}`);
    await k.says(next, NO_MEETING);
    assert.equal(ws.state().source, 'none');
    assert.equal(k.log().at(-1), 'Meeting window closed');
    await k.says(next, MEETING);
    ws.says({ action: 'toggleMute' });
    assert.deepEqual([child.lines, next.lines], [[], ['mute']]);
  }
});

test('an exe that can\'t be launched is replaced by the script at once, and one that keeps stopping after the third time', async () => {
  for (const how of ['throw', 'nopid']) {
    const k = helper({ launch: how });
    if (how === 'nopid') k.lateErrors.shift()();
    const script = k.spawned.at(-1);
    assert.deepEqual([script.file, script.args], ['powershell.exe', scriptArgs(k)]);
    assert.match(k.log()[0], /^Teams bridge failed to launch via edge-native, using powershell instead: spawn /);
    assert.equal(k.log()[1], `Started Teams bridge (pid ${script.pid}) via powershell`);
    // The script is what the widget's buttons go to.
    await k.says(script, MEETING);
    k.widget().says({ action: 'toggleHand' });
    assert.deepEqual(script.lines, ['hand']);
  }

  const k = helper();
  for (let i = 0; i < 3; i++) { k.ends(k.spawned.at(-1), 1, 200); k.tick(3000); }
  assert.deepEqual(k.spawned.map(c => c.kind), ['exe', 'exe', 'exe', 'script']);
  assert.match(k.log().at(-2), /^Teams bridge: edge-native stopped within 10s of starting, 3 times in a row\. PowerShell \(teams-uia\.ps1\) runs it from here on, until the helper restarts$/);
  k.ends(k.spawned.at(-1), 1, 200);
  k.tick(3000);
  assert.equal(k.spawned.at(-1).kind, 'script');
});

test('a button pressed while the next bridge could not be launched, before Node says so, is not written to it', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  await k.says(child, MEETING);
  k.ends(child, 1);
  k.exe = 'nopid';
  k.tick(3000);
  const failed = k.spawned[1];
  assert.equal(failed.pid, undefined);
  ws.says({ action: 'toggleMute' });
  assert.deepEqual([failed.lines, failed.lost], [[], undefined]);
  assert.equal(k.log().at(-1), 'Can\'t mute: UI Automation bridge not running');
  // Node says so: the script takes over, and the next press goes to it.
  k.lateErrors.shift()();
  assert.equal(k.spawned[2].kind, 'script');
  ws.says({ action: 'toggleMute' });
  assert.deepEqual(k.spawned[2].lines, ['mute']);
});

test('a line written to a bridge that has just died is lost, and the helper goes on', async () => {
  const k = helper(), ws = k.widget(), [child] = k.spawned;
  await k.says(child, MEETING);
  k.dies(child);
  ws.says({ action: 'toggleMute' });
  ws.says({ action: 'toggleVideo' });
  assert.equal(child.lost, 2);
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  assert.doesNotThrow(() => child.stdin.emit('error', epipe()));
  assert.deepEqual(k.log().slice(-3), ['Action (uia): mute', 'Action (uia): video', 'Teams bridge: a line written to it was lost: write EPIPE']);
  k.ends(child, null);
  k.tick(3000);
  assert.equal(k.spawned.length, 2);
});

test('stop() ends the bridge for good', () => {
  const k = helper(), [child] = k.spawned;
  k.stop();
  assert.deepEqual([child.stdin.ended, child.kills, k.calendar.stopped], [true, 1, true]);
  k.ends(child, null);
  assert.deepEqual([k.spawned.length, k.timers.length], [1, 0]);
  assert.equal(k.log().some(l => l.includes('exited')), false);
});
