'use strict';
const test = require('node:test');
const assert = require('node:assert');
const http = require('http');
const os = require('os');
const helper = require('../helper');

const ME = os.userInfo().username;
const snap = () => JSON.parse(helper._snapshot());
const start = (id, user = ME) => helper._onEvent({ session_id: id, hook_event_name: 'UserPromptSubmit', cwd: '/x/app', prompt: 'hi', user });
const end = id => helper._onEvent({ session_id: id, hook_event_name: 'SessionEnd' });
const lim = (percentUsed, kind = 'five_hour') => ({ kind, percentUsed, resetsAt: '2030-01-01T00:00:00Z' });
const post = (path, headers, body = '{}') => new Promise((ok, no) => {
  const req = http.request({ host: '127.0.0.1', port: 6795, path, method: 'POST', headers }, res => { res.resume(); ok(res.statusCode); });
  req.on('error', no); req.end(body);
});
test.after(() => helper.stop());

test('without the plugin a session has only what the hook sent', () => {
  start('plain');
  const { sessions, limits } = snap();
  assert.deepEqual(Object.keys(sessions[0]).sort(), ['account', 'id', 'message', 'project', 'since', 'state', 'task', 'title']);
  assert.deepEqual(limits, []);
  end('plain');
});

test('live data lands on its own session', () => {
  start('one'); start('two');
  helper._onLive({ session_id: 'one', context: 41.6, steps: { done: 2, total: 5, now: 'Write it' }, agents: [{ name: 'Explore', doing: 'Read · a.js', since: 5 }] });
  helper._onLive({ session_id: 'two', context: 7, agents: [] });
  const by = Object.fromEntries(snap().sessions.map(s => [s.id, s]));
  assert.equal(by.one.context, 42);
  assert.deepEqual(by.one.steps, { done: 2, total: 5, now: 'Write it' });
  assert.deepEqual(by.one.agents, [{ name: 'Explore', doing: 'Read · a.js', since: 5 }]);
  assert.equal(by.two.context, 7);
  assert.deepEqual(by.two.agents, []);
  end('one'); end('two');
  assert.equal(snap().sessions.length, 0);
});

test('users keep their own limits, shown only while they have a session', () => {
  start('mine'); start('theirs', 'other-user');
  helper._onLive({ session_id: 'mine', user: ME, limitsAt: 10, limits: [lim(20)] });
  helper._onLive({ session_id: 'theirs', user: 'other-user', limitsAt: 11, limits: [lim(90)] });
  assert.deepEqual(snap().limits.map(l => [l.account, l.windows[0].percent]), [['', 20], ['other-user', 90]]);
  end('theirs');
  assert.deepEqual(snap().limits.map(l => l.account), ['']);
  end('mine');
});

test('an idle session\'s older limits do not replace newer ones', () => {
  start('busy'); start('idle');
  helper._onLive({ session_id: 'busy', user: ME, limitsAt: 200, limits: [lim(50)] });
  helper._onLive({ session_id: 'idle', user: ME, limitsAt: 100, limits: [lim(30)] });
  assert.equal(snap().limits[0].windows[0].percent, 50);
  end('busy'); end('idle');
});

test('a repeat of the same data is no change, and junk is harmless', () => {
  start('same');
  const e = { session_id: 'same', context: 10, agents: [] };
  assert.equal(helper._onLive(e), true);
  assert.equal(helper._onLive(e), false);
  helper._onLive({ session_id: 'same', context: 'x', steps: 3, agents: [null, 4, {}], user: ME, limitsAt: 999, limits: [null, { kind: 'five_hour' }] });
  assert.equal(snap().sessions[0].context, undefined);
  end('same');
});

const far = (id, r, more = {}) => helper._onLive({ session_id: id, remote: { host: 'box', cwd: '/home/me/repo', state: 'working', ...r }, ...more });
const week = (percentUsed, day) => ({ kind: 'seven_day', percentUsed, resetsAt: `2030-01-0${day}T00:00:00Z` });

test('a session on another machine shows with its name, state and end', () => {
  far('far', { title: 'T', task: 'first', message: 'now' }, { context: 5 });
  let s = snap().sessions[0];
  assert.deepEqual([s.account, s.project, s.title, s.state, s.message, s.context], ['box', 'repo', 'T', 'working', 'now', 5]);
  far('far', { state: 'waiting', waitingFor: 'permission prompt' });
  s = snap().sessions[0];
  assert.deepEqual([s.state, s.message], ['waiting', 'Needs your OK']);
  helper._check();
  assert.equal(snap().sessions[0].state, 'waiting');
  far('far', { ended: true });
  assert.equal(snap().sessions.length, 0);
});

test('another machine cannot take over a session of this PC, and goes when it falls silent', t => {
  start('here');
  helper._onLive({ session_id: 'here', context: 50, agents: [{ name: 'A' }] });
  far('here', { title: 'X' }, { context: 1, limitsAt: 9e15, limits: [week(99, 9)] }); far('here', { ended: true }); far('gone', {});
  const here = snap().sessions.find(s => s.id === 'here');
  assert.deepEqual([here.account, here.title, here.context, here.agents[0].name], ['', '', 50, 'A']);
  assert.ok(!JSON.stringify(snap().limits).includes('99'));
  const real = Date.now;
  t.after(() => { Date.now = real; });
  Date.now = () => real() + 100e3; helper._check();
  assert.deepEqual(snap().sessions.map(s => s.id), ['here']);
  Date.now = real; end('here');
});

test('one set of limits for the same account on another machine, two for different ones', () => {
  start('pc');
  helper._onLive({ session_id: 'pc', user: ME, limitsAt: 5000, limits: [week(40, 2)] });
  far('far', {}, { limitsAt: 6000, limits: [week(45, 2)] });
  assert.deepEqual(snap().limits.map(l => [l.account, l.windows.at(-1).percent]), [['', 45]]);
  far('far', {}, { limitsAt: 7000, limits: [week(9, 5)] });
  assert.deepEqual(snap().limits.map(l => [l.account, l.windows.at(-1).percent]), [['', 40], ['box', 9]]);
  far('far', { ended: true }); end('pc');
});

test('what the plugin said is dropped after 90 seconds of silence', t => {
  start('quiet');
  helper._onLive({ session_id: 'quiet', context: 10, agents: [{ name: 'A' }] });
  const real = Date.now;
  t.after(() => { Date.now = real; });
  Date.now = () => real() + 80e3; helper._check();
  assert.equal(snap().sessions[0].context, 10);
  Date.now = () => real() + 100e3; helper._check();
  assert.equal(snap().sessions[0].context, undefined);
  assert.equal(snap().sessions[0].agents, undefined);
  Date.now = real; end('quiet');
});

test('web pages cannot post', async () => {
  for (const path of ['/event', '/live']) {
    assert.equal(await post(path, {}), 403);
    assert.equal(await post(path, { 'x-claude-edge': '1', origin: 'https://example.com' }), 403);
    assert.equal(await post(path, { 'x-claude-edge': '1' }, 'null'), 400);
    assert.equal(await post(path, { 'x-claude-edge': '1' }), 204);
  }
});
