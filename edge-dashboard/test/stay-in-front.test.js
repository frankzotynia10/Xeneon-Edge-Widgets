'use strict';
// The dashboard, the taskbar and the sleep cover, with a made-up window. And the question to the helper, with a real
// server on a port of its own.
const test = require('node:test');
const assert = require('node:assert');
const http = require('http');
const { stayInFront, coverIsOn } = require('../stay-in-front.js');

// `says`: what the helper answers the next time. tick() is the half second that has passed, and returns what the window was told.
function kit({ top = true, visible = true, destroyed = false } = {}) {
  const k = { says: false, time: 1000, top, told: [] };
  const win = { isDestroyed: () => destroyed, isVisible: () => visible, isAlwaysOnTop: () => k.top, moveTop: () => k.told.push('moveTop'),
    setAlwaysOnTop: (on, level) => { k.top = on; k.told.push(on ? `top ${level}` : 'not top'); } };
  k.win = win;
  const go = stayInFront({ window: () => k.win, asks: done => done(k.says), now: () => k.time });
  k.tick = () => { k.told = []; k.time += 500; go(); return k.told; };
  return k;
}

test('goes in front of the taskbar every time while the cover is off', () => {
  const k = kit();
  for (let i = 0; i < 3; i++) assert.deepEqual(k.tick(), ['moveTop']);
});

test('gets out of the way of the cover once, leaves it alone, and comes back when it is off', () => {
  const k = kit();
  k.tick();
  k.says = true;
  assert.deepEqual(k.tick(), ['not top']);
  for (let i = 0; i < 20; i++) assert.deepEqual(k.tick(), []);
  k.says = false;
  assert.deepEqual(k.tick(), ['top screen-saver', 'moveTop']);
  assert.deepEqual(k.tick(), ['moveTop']);
});

test('a window that is made while the cover is on gets out of the way too', () => {
  const k = kit();
  k.says = true; k.tick();
  k.top = true;
  assert.deepEqual(k.tick(), ['not top']);
});

test('without an answer the taskbar still loses', () => {
  const k = kit();
  k.says = null;
  for (let i = 0; i < 3; i++) assert.deepEqual(k.tick(), ['moveTop']);
});

test('a missed answer does not uncover the dashboard, a helper that is gone does', () => {
  const k = kit();
  k.says = true; k.tick();
  k.says = null;
  const told = Array.from({ length: 7 }, () => k.tick());
  assert.deepEqual(told, [[], [], [], [], [], ['top screen-saver', 'moveTop'], ['moveTop']]);   // after 3 s
});

test('leaves a hidden window, a closed one and none alone', () => {
  for (const k of [kit({ visible: false }), kit({ destroyed: true })]) for (k.says of [false, true]) assert.deepEqual(k.tick(), []);
  const k = kit(); k.win = null;
  assert.deepEqual(k.tick(), []);
});

// Asks a server that answers with `answer`; without one, a port where nobody listens.
async function ask(answer) {
  const asked = [];
  const srv = http.createServer((req, res) => { asked.push(req.url); answer(res); });
  await new Promise(r => srv.listen(0, '127.0.0.1', r));
  const { port } = srv.address();
  const close = () => new Promise(r => { srv.close(r); srv.closeAllConnections(); });
  if (!answer) await close();
  const from = Date.now();
  const on = await new Promise(r => coverIsOn(r, port));
  const took = Date.now() - from;
  if (answer) await close();
  return { on, took, asked };
}

test('asks the helper for the state of the cover', async () => {
  for (const sleeping of [true, false]) {
    const { on, asked } = await ask(res => res.end(JSON.stringify({ sleeping, running: true })));
    assert.equal(on, sleeping); assert.deepEqual(asked, ['/sleep/status']);
  }
});

test('no helper, one that hangs and an answer that is something else: nobody says so, and in time for the next turn', async () => {
  for (const answer of [null, () => {}, res => res.end('hello'), res => res.end('null'), res => res.end('{}'), res => res.end('{"sleeping":"yes"}'), res => res.end('x'.repeat(5000)), res => res.destroy()]) {
    const { on, took } = await ask(answer);
    assert.equal(on, null, String(answer)); assert.ok(took < 490, `${answer}: ${took} ms`);
  }
});
