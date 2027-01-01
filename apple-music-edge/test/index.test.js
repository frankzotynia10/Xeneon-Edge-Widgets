'use strict';
// helper/index.js itself: which player the star and the library belong to (see fakes.js for what is made up).
const test = require('node:test');
const assert = require('node:assert');
const { helper, settle, cleanUp } = require('./fakes');
test.after(cleanUp);

const APPLE = 'AppleInc.AppleMusicWin_nzyj5cx40ttqa!App', RUST = 'C:\\Tools\\apple-music-rust.exe';
const song = (app, more = {}) => ({ type: 'state', active: true, app, status: 'Playing', title: 'Song', artist: 'Artist', album: 'Album', trackKey: 'Song|Artist',
  position: 10, duration: 200, canNext: true, canPrev: true, art: 'data:,x', ...more });
const NONE = { type: 'state', active: false };
const window_ = favorite => ({ type: 'ext', available: true, shuffle: false, repeat: 'off', favorite, hasTrack: true });
const NO_WINDOW = { type: 'ext', available: false, shuffle: false, repeat: 'off', favorite: null, hasTrack: false };
const said = (favourite, more = {}) => ({ type: 'state', protocol: 1, song: { id: '7', title: 'Song', artist: 'Artist' }, favourite, can_favourite: true, ...more });

// A helper and a widget. `rust`: what apple-music-rust says first, when it is open with its setting on.
async function start({ rust } = {}) {
  const k = helper(), ws = k.widget();
  await settle();   // the app was not there yet
  if (rust) { k.appOpen = true; k.t.tick(5000); await k.pipe.says(rust); }
  return Object.assign(k, { ws, star: () => [ws.state.rustApp, ws.state.favorite] });
}
const answer = ws => { const { type, rid, ...rest } = ws.got.at(-1); assert.equal(type, 'browse'); return rest; };

test('the star is apple-music-rust\'s while it is shown, whatever uia.ps1 says', async () => {
  const k = await start({ rust: said(true) });
  await k.media.says(song(RUST));
  assert.deepEqual(k.star(), ['ready', true]);
  await k.uia.says(NO_WINDOW);
  assert.deepEqual(k.star(), ['ready', true]);
  await k.uia.says(window_(false));   // Apple's app is open too
  assert.deepEqual(k.star(), ['ready', true]);
  await k.pipe.says(said(false));
  assert.deepEqual(k.star(), ['ready', false]);
  await k.pipe.says(said(false, { can_favourite: false }));
  assert.deepEqual(k.star(), ['ready', null]);
});

test('the star is Apple\'s while its app is shown, whatever apple-music-rust says', async () => {
  const k = await start({ rust: said(true) });
  await k.uia.says(window_(false));
  await k.media.says(song(APPLE));
  const sent = k.ws.got.length;
  await k.pipe.says(said(false), said(true));
  assert.equal(k.ws.got.length, sent);
  assert.deepEqual(k.star(), [undefined, false]);

  await k.ws.says({ action: 'favorite' });
  assert.deepEqual(k.star(), [undefined, true]);
  assert.deepEqual([k.uia.lines, k.pipe.sent], [['{"id":1,"cmd":"favorite"}'], []]);

  // The same song in the other player: the star and the library change hands.
  await k.media.says(song(RUST));
  assert.deepEqual(k.star(), ['ready', true]);
  await k.pipe.says(said(false));
  await k.media.says(song(APPLE));
  assert.deepEqual(k.star(), [undefined, true]);
});

test('the same song in the other player: sent once, and the progress bar goes on where it is', async () => {
  const k = await start({ rust: said(true) });
  const line = { updatedAt: 1, canShuffle: true };   // the same timeline on both lines: no news about the position
  await k.media.says(song(RUST, { ...line, shuffle: false }));
  k.t.tick(4000);
  const sent = k.ws.got.length;
  await k.media.says(song(APPLE, { ...line, shuffle: true }));
  assert.deepEqual([k.star(), k.ws.state.shuffle, k.ws.state.position], [[undefined, null], true, 14]);
  assert.equal(k.ws.got.length, sent + 1);
});

test('the player that is gone takes its star along', async () => {
  const k = await start({ rust: said(true) });
  await k.uia.says(window_(false));
  await k.media.says(song(RUST));
  assert.deepEqual(k.star(), ['ready', true]);
  await k.media.says(NONE);   // Apple's window is there
  assert.deepEqual(k.star(), [undefined, false]);
});

test('without a player Apple\'s window comes first, then apple-music-rust', async () => {
  const k = await start({ rust: said(false, { song: null, can_favourite: false }) });
  await k.media.says(NONE);
  assert.equal(k.ws.state.rustApp, 'ready');
  await k.uia.says(window_(null));
  assert.equal(k.ws.state.rustApp, undefined);
  await k.uia.says(NO_WINDOW);
  assert.equal(k.ws.state.rustApp, 'ready');
  await k.uia.says(window_(null));
  k.uia.emit('exit', 1);
  assert.equal(k.ws.state.rustApp, 'ready');
  k.pipe.destroy();
  assert.equal(k.ws.state.rustApp, undefined);
});

test('a tap goes to apple-music-rust with the song, and the progress bar doesn\'t jump', async () => {
  const k = await start({ rust: said(false) });
  await k.media.says(song(RUST));
  k.t.tick(4000);
  await k.ws.says({ action: 'favorite' });
  assert.deepEqual([k.star(), k.ws.state.position], [['ready', true], 14]);
  assert.deepEqual(k.pipe.sent, [{ id: 1, command: 'set_favourite', favourite: true, song: '7' }]);
  await k.pipe.says({ type: 'answer', id: 1, ok: false, error: 'not_playing' });
  assert.deepEqual(k.star(), ['ready', false]);
  assert.deepEqual(k.uia.lines, []);
});

test('apple-music-rust that can\'t be reached: no star, and the widget is told', async () => {
  const k = await start();
  await k.media.says(song(RUST));
  assert.deepEqual(k.star(), ['off', null]);
  await k.ws.says({ action: 'favorite' });
  await k.ws.says({ action: 'browse', req: 'playlists', rid: 1, rustApp: true });
  assert.deepEqual(answer(k.ws), { req: 'playlists', ok: false, error: 'apple-music-rust is not connected' });
  assert.deepEqual(k.uia.lines, []);

  k.appOpen = true;
  k.t.tick(5000);
  await k.pipe.says(said(true));
  assert.deepEqual(k.star(), ['ready', true]);
  k.pipe.destroy();
  assert.deepEqual(k.star(), ['off', null]);
});

test('the library of apple-music-rust: its playlists, and playing or shuffling one', async () => {
  const k = await start({ rust: said(false) }), { ws } = k;
  await k.media.says(song(RUST));
  await ws.says({ action: 'browse', req: 'playlists', rid: 1, rustApp: true });
  await k.pipe.says({ type: 'answer', id: 1, ok: true, playlists: [{ id: 'p.1', name: 'Road' }] });
  assert.deepEqual(answer(ws), { req: 'playlists', ok: true, data: { playlists: [{ id: 'p.1', name: 'Road' }] } });

  for (const [i, shuffle] of [[2, false], [3, true]]) {
    await ws.says({ action: 'browse', req: 'playAll', rid: i, target: 'p.1', shuffle, rustApp: true });
    assert.deepEqual(k.pipe.sent.at(-1), { id: i, command: 'play_playlist', playlist: 'p.1', shuffle });
    await k.pipe.says({ type: 'answer', id: i, ok: true });
    assert.deepEqual(answer(ws), { req: 'playAll', ok: true });
  }
  // The app wants true or false, whatever the widget sends.
  await ws.says({ action: 'browse', req: 'playAll', rid: 4, target: 'p.1', rustApp: true });
  assert.deepEqual(k.pipe.sent.at(-1), { id: 4, command: 'play_playlist', playlist: 'p.1', shuffle: false });
  for (const req of ['list', 'play', 'search']) {
    await ws.says({ action: 'browse', req, rid: 9, target: 'p.1', rustApp: true });
    assert.deepEqual(answer(ws), { req, ok: false, error: 'apple-music-rust doesn\'t offer that to other programs' });
  }
  assert.deepEqual([k.pipe.sent.length, k.uia.lines], [4, []]);
});

test('what was asked of one player never goes to the other', async () => {
  const k = await start({ rust: said(false) }), { ws } = k;
  await k.media.says(song(RUST));
  await ws.says({ action: 'browse', req: 'playAll', rid: 1, target: 'playlist-of-apple' });
  assert.deepEqual(answer(ws), { req: 'playAll', ok: false, error: 'This widget needs an update for apple-music-rust' });
  await k.media.says(song(APPLE));
  await ws.says({ action: 'browse', req: 'playAll', rid: 2, target: 'p.1', rustApp: true });
  assert.equal(answer(ws).ok, false);
  assert.deepEqual([k.pipe.sent, k.uia.lines], [[], []]);
});

test('Apple\'s library is asked as before, and its state has nothing new in it', async () => {
  const k = await start({ rust: said(true) }), { ws } = k;
  await k.uia.says(window_(true));
  await k.media.says(song(APPLE));
  await ws.says({ action: 'browse', req: 'list', rid: 4, target: 'songs', offset: 0, count: 40 });
  assert.deepEqual(k.uia.lines, ['{"id":1,"cmd":"list","target":"songs","offset":0,"count":40}']);
  await k.uia.says({ type: 'reply', id: 1, ok: true, data: { total: 0, items: [] } });
  assert.deepEqual(answer(ws), { req: 'list', ok: true, data: { total: 0, items: [] } });
  assert.ok(!('rustApp' in ws.state));
});

test('stop() closes the connection, and nothing tries again', async () => {
  const k = await start({ rust: said(true) });
  const { dials } = k;
  k.stop();
  assert.equal(k.pipe.destroyed, true);
  k.t.tick(60_000);
  assert.equal(k.dials, dials);

  const waits = await start();   // the app is not there: the next try is waiting
  waits.stop();
  waits.t.tick(60_000);
  assert.equal(waits.dials, 1);
});
