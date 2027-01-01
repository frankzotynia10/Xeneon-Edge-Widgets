'use strict';
// helper/rust-app.js against a real named pipe with a made-up app behind it. Only its timers are made up.
const test = require('node:test');
const assert = require('node:assert');
const net = require('net');
const { once } = require('node:events');
const { RETRY_MS, ANSWER_MS, SETTLE_MS, MAX_SENT, MAX_LINE, pipePath, rustApp } = require('../helper/rust-app.js');
const { timers } = require('./fakes');

let pipes = 0;
const state = (favourite, more = {}) => ({ type: 'state', protocol: 1, song: { id: '1', title: 'Song', artist: 'Artist' }, favourite, can_favourite: true, ...more });
const until = async (what, ms = 5000) => {
  for (const end = Date.now() + ms; !what();) { assert.ok(Date.now() < end, `waited for ${what}`); await new Promise(r => setTimeout(r, 2)); }
};

// An app on a pipe of its own, and the client on it. `open: false`: the app is not there yet.
async function setup(t, { open = true } = {}) {
  const clock = timers();
  const k = { clock, path: `\\\\.\\pipe\\edge-widgets-test-${process.pid}-${++pipes}`, got: [], logs: [], changes: 0, conns: [] };
  k.open = async () => {
    k.server = net.createServer(c => {
      k.conns.push(c); k.conn = c;
      let text = '';
      c.on('error', () => {});
      c.on('data', d => { text += d; const lines = text.split('\n'); text = lines.pop(); k.got.push(...lines.map(l => JSON.parse(l))); });
    });
    k.server.listen(k.path);
    await once(k.server, 'listening');
  };
  k.says = (...messages) => { for (const m of messages) k.conn.write(JSON.stringify(m) + '\n'); };
  k.close = async () => { for (const c of k.conns) c.destroy(); const s = k.server; k.server = null; if (s) await new Promise(r => s.close(r)); };
  k.app = rustApp({ connect: net.connect, setTimeout: clock.setTimeout, clearTimeout: clock.clearTimeout, log: (...a) => k.logs.push(a.join(' ')), changed: () => { k.changes++; if (k.broken) throw new Error('broken'); }, path: k.path });
  t.after(async () => { k.app.stop(); await k.close(); });
  if (open) await k.open();
  k.app.start();
  // Connected, and the app has said `first`.
  k.joined = async (first = state(false)) => { await until(() => k.conn); k.says(first); await until(() => k.app.connected()); };
  return k;
}
const retry = k => until(() => k.clock.list.length).then(() => k.clock.tick(RETRY_MS));

test('the pipe has the letters and digits of the user name', () => {
  assert.equal(pipePath('Ann-Marie B. 2'), '\\\\.\\pipe\\apple-music-rust-control-AnnMarieB2');
  assert.equal(pipePath('Zoë_Œ!'), '\\\\.\\pipe\\apple-music-rust-control-ZoëŒ');
  assert.equal(pipePath(undefined), '\\\\.\\pipe\\apple-music-rust-control-');
});

test('without the app it tries again every 5 s and says nothing, and finds it when it is there', async t => {
  const k = await setup(t, { open: false });
  for (let i = 0; i < 3; i++) await retry(k);
  await until(() => k.clock.list.length);
  assert.deepEqual([k.logs, k.changes, k.app.connected(), k.app.favorite()], [[], 0, false, null]);
  await assert.rejects(k.app.playlists(), { message: 'apple-music-rust is not connected' });
  k.app.tapFavorite();

  await k.open();
  await retry(k);
  await k.joined();
  assert.deepEqual([k.logs, k.app.favorite()], [['Connected to apple-music-rust'], false]);
});

test('the connection that is lost is said once, its open requests fail, and it comes back', async t => {
  const k = await setup(t);
  await k.joined(state(true));
  const open = assert.rejects(k.app.playlists(), { message: 'apple-music-rust is not connected' });
  await until(() => k.got.length);
  await k.close();
  await open;
  assert.deepEqual([k.app.connected(), k.app.favorite()], [false, null]);
  for (let i = 0; i < 3; i++) await retry(k);
  await until(() => k.clock.list.length);
  assert.deepEqual(k.logs, ['Connected to apple-music-rust', 'Lost the connection to apple-music-rust']);
  await k.open(); k.conn = null;
  await retry(k);
  await k.joined(state(true));
  assert.deepEqual([k.app.favorite(), k.logs.length], [true, 3]);
});

test('a write on a pipe that is closing harms nobody', async t => {
  const k = await setup(t);
  await k.joined();
  const answers = [];
  k.conn.destroy();
  for (let i = 0; i < 50 && k.app.connected(); i++) {
    answers.push(k.app.playlists().then(() => 'ok', e => e.message));
    k.app.tapFavorite();
    await new Promise(r => setImmediate(r));
  }
  await until(() => !k.app.connected());
  assert.ok(answers.length);
  assert.deepEqual([...new Set(await Promise.all(answers))], ['apple-music-rust is not connected']);
});

test('one program too many is put out without a word', async t => {
  const k = await setup(t);
  await until(() => k.conn);
  k.conn.destroy();
  await until(() => k.clock.list.length);
  assert.deepEqual([k.logs, k.changes], [[], 0]);
});

test('lines arrive in pieces, also in the middle of a character, and several at once', async t => {
  const k = await setup(t);
  await k.joined();
  const list = k.app.playlists();
  await until(() => k.got.length);
  const playlists = [{ id: 'p.1', name: 'Été à la plage 🏖' }, { id: 'db:2', name: 'Röad' }];
  const bytes = Buffer.from(JSON.stringify({ type: 'answer', id: k.got[0].id, ok: true, playlists: [...playlists, { id: 5, name: 'x' }, null] }) + '\n');
  for (const byte of bytes) { k.conn.write(Buffer.from([byte])); await new Promise(r => setImmediate(r)); }
  assert.deepEqual(await list, playlists);
  k.conn.write(`${JSON.stringify(state(true))}\n${JSON.stringify(state(false))}\n${JSON.stringify(state(true))}\n`);
  await until(() => k.app.favorite() === true);
});

test('a long list of playlists fits, and a line without an end closes the connection', async t => {
  const k = await setup(t);
  await k.joined();
  const many = Array.from({ length: 5000 }, (_, i) => ({ id: `p.${i}`, name: `Playlist ${i} ${'é'.repeat(40)}` }));
  const list = k.app.playlists();
  await until(() => k.got.length);
  k.says({ type: 'answer', id: k.got[0].id, ok: true, playlists: many });
  assert.deepEqual(await list, many);

  const open = assert.rejects(k.app.playlists(), { message: 'apple-music-rust is not connected' });
  k.conn.write(Buffer.alloc(MAX_LINE + 1, 'x'));
  await open;
  assert.equal(k.app.connected(), false);
});

test('what it does not know is passed over', async t => {
  const k = await setup(t);
  await until(() => k.conn);
  k.conn.write('\n  \nnot json\nnull\n5\n[]\n"x"\n{}\n{"type":"news"}\n{"type":"answer"}\n{"type":"answer","id":99,"ok":true}\n{"type":"answer","id":null,"ok":false,"error":"not_json"}\n');
  k.says(state(true, { protocol: 2 }), state(true, { protocol: 3 }), state(true, { song: { id: '1', year: 1999 }, mood: 'good' }));
  await until(() => k.app.connected());
  assert.equal(k.app.favorite(), true);
  assert.deepEqual(k.logs, ['apple-music-rust speaks version 2 of its control channel, this helper only version 1', 'Connected to apple-music-rust']);
});

test('no line can throw into the helper, and the lines after it still count', async t => {
  const k = await setup(t);
  await k.joined();
  const deep = '['.repeat(200_000) + ']'.repeat(200_000), noText = '{"toString":1,"valueOf":1}';
  for (const [error, type] of [[noText, 'object'], [deep, 'object'], ['7', 'number']]) {
    k.got.length = 0;
    const list = assert.rejects(k.app.playlists(), { message: `apple-music-rust said no (${type})` });
    await until(() => k.got.length);
    k.conn.write(`{"type":"answer","id":${k.got[0].id},"ok":false,"error":${error}}\n`);
    await list;
  }
  for (const odd of [noText, deep]) {
    k.conn.write(`${odd}\n{"type":${odd}}\n{"type":"answer","id":${odd},"ok":${odd}}\n{"type":"state","protocol":${odd}}\n`);
    k.conn.write(`{"type":"state","protocol":1,"song":{"id":${odd}},"favourite":${odd},"can_favourite":${odd}}\n`);
  }
  k.says(state(true));
  await until(() => k.app.favorite() === true);
  assert.deepEqual(k.logs, ['Connected to apple-music-rust', 'apple-music-rust speaks an unknown version of its control channel, this helper only version 1']);

  // Also when what it is for goes wrong: said once.
  k.broken = true;
  const { changes } = k;
  k.says(state(false), state(true), state(false));
  await until(() => k.changes === changes + 3);
  k.broken = false;
  assert.equal(k.app.favorite(), false);
  assert.deepEqual(k.logs.slice(2), ['A line from apple-music-rust went wrong, later ones are not logged: broken']);
});

test('no star without a song, for a station, or when the app does not say', async t => {
  const k = await setup(t);
  await k.joined(state(true));
  for (const more of [{ song: null, can_favourite: false }, { can_favourite: false }, { song: null }, { song: 'x' }, { song: { id: 5 } }, { can_favourite: undefined }]) {
    k.says(state(true));
    await until(() => k.app.favorite() === true);
    k.says(state(true, more));
    await until(() => k.app.favorite() === null);
    k.app.tapFavorite();
  }
  assert.deepEqual(k.got, []);
});

test('a tap on the star shows at once and is sent with the song', async t => {
  const k = await setup(t);
  await k.joined();
  const { changes } = k;
  k.app.tapFavorite();
  assert.deepEqual([k.app.favorite(), k.changes], [true, changes + 1]);
  await until(() => k.got.length);
  assert.deepEqual(k.got, [{ id: 1, command: 'set_favourite', favourite: true, song: '1' }]);
  // News that left before the answer doesn't take it back. What comes after it counts.
  k.says(state(false));
  await until(() => k.changes === changes + 2);
  assert.equal(k.app.favorite(), true);
  k.says({ type: 'answer', id: 1, ok: true }, state(true));
  await until(() => k.changes === changes + 3);
  assert.equal(k.app.favorite(), true);
  k.says(state(false));   // Apple refused it
  await until(() => k.app.favorite() === false);
});

test('the star goes back when the app says no, says nothing, or took it and nothing came of it', async t => {
  const k = await setup(t);
  await k.joined();
  k.app.tapFavorite();
  k.says({ type: 'answer', id: 1, ok: false, error: 'not_a_song' });
  await until(() => k.app.favorite() === false);

  k.app.tapFavorite();
  k.clock.tick(ANSWER_MS - 1);
  assert.equal(k.app.favorite(), true);
  k.clock.tick(1);
  assert.equal(k.app.favorite(), false);

  k.app.tapFavorite();
  k.says({ type: 'answer', id: 3, ok: true });
  await until(() => k.clock.list.some(x => x.at === k.clock.time + SETTLE_MS));
  k.clock.tick(SETTLE_MS);
  assert.equal(k.app.favorite(), false);
  assert.deepEqual(k.logs.slice(1), ['Favorite failed: This can\'t be a favorite', 'Favorite failed: apple-music-rust took too long to respond']);
});

test('two quick taps end where the second one says, and a tap is not carried to the next song', async t => {
  const k = await setup(t);
  await k.joined();
  k.app.tapFavorite(); k.app.tapFavorite();
  assert.equal(k.app.favorite(), false);
  await until(() => k.got.length === 2);
  assert.deepEqual(k.got.map(c => c.favourite), [true, false]);
  const { changes } = k;
  k.says({ type: 'answer', id: 1, ok: true }, state(true));
  await until(() => k.changes > changes);
  assert.equal(k.app.favorite(), false);
  k.says({ type: 'answer', id: 2, ok: true }, state(false));
  await until(() => k.changes > changes + 1);
  assert.equal(k.app.favorite(), false);

  k.app.tapFavorite();
  k.says(state(false, { song: { id: '2' } }));
  await until(() => k.app.favorite() === false);
  k.says({ type: 'answer', id: 3, ok: false, error: 'not_playing' });
  await until(() => k.logs.includes('Favorite failed: Another song is playing by now'));
  assert.equal(k.app.favorite(), false);
});

test('the time of an earlier tap doesn\'t end a later one', async t => {
  const k = await setup(t);
  await k.joined();
  k.app.tapFavorite();
  k.says({ type: 'answer', id: 1, ok: true }, state(true));
  const { changes } = k;
  await until(() => k.changes > changes);
  k.app.tapFavorite();
  assert.equal(k.app.favorite(), false);
  k.clock.tick(SETTLE_MS);   // the first tap's
  assert.equal(k.app.favorite(), false);
});

test('a tap is not carried to the next connection', async t => {
  const k = await setup(t);
  for (const taken of [false, true]) {
    await k.joined();
    k.got.length = 0;
    k.app.tapFavorite();
    await until(() => k.got.length);
    if (taken) { k.says({ type: 'answer', id: k.got[0].id, ok: true }); await until(() => k.clock.list.some(x => x.at === k.clock.time + SETTLE_MS)); }
    k.conn.destroy(); k.conn = null;
    await until(() => !k.app.connected());
    await retry(k);
    await k.joined();
    assert.equal(k.app.favorite(), false);
  }
});

test('a playlist is played or shuffled, and a refusal is a sentence', async t => {
  const k = await setup(t);
  await k.joined();
  for (const [shuffle, answer, message] of [
    [false, { ok: true }], [true, { ok: true }],
    [false, { ok: false, error: 'no_such_playlist' }, 'That playlist is not in apple-music-rust any more'],
    [false, { ok: false, error: 'busy' }, 'apple-music-rust took too long to respond'],
    [false, { ok: false, error: 'constructor' }, 'apple-music-rust said no (constructor)'],
    [false, {}, 'apple-music-rust said no (undefined)']
  ]) {
    k.got.length = 0;
    const play = k.app.play('p.1', shuffle).then(() => undefined, e => e.message);
    await until(() => k.got.length);
    const { id, ...command } = k.got[0];
    assert.deepEqual(command, { command: 'play_playlist', playlist: 'p.1', shuffle });
    k.says({ type: 'answer', id, ...answer });
    assert.equal(await play, message);
  }
  assert.deepEqual(k.clock.list, []);   // nothing waits for an answer that came
  await assert.rejects(k.app.play('x'.repeat(MAX_SENT), false), { message: 'That is too long for apple-music-rust' });
  assert.equal(k.app.connected(), true);
});

test('stop() ends it for good', async t => {
  const k = await setup(t);
  await k.joined();
  const closed = once(k.conn, 'close');
  k.app.stop();
  await closed;
  await until(() => !k.app.connected());
  assert.deepEqual([k.clock.list, k.logs], [[], ['Connected to apple-music-rust']]);

  const waits = await setup(t, { open: false });
  await until(() => waits.clock.list.length);
  waits.app.stop();
  assert.deepEqual(waits.clock.list, []);
});

test('a pipe that can\'t be asked for is tried again too', () => {
  const clock = timers();
  let dials = 0;
  const app = rustApp({ connect() { dials++; throw new Error('bad path'); }, setTimeout: clock.setTimeout, clearTimeout: clock.clearTimeout, log() {}, changed() {} });
  app.start();
  clock.tick(RETRY_MS);
  assert.equal(dials, 2);
});
