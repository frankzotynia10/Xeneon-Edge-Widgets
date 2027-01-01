'use strict';
// Pure logic only: nothing here starts a process or talks to a player.
const test = require('node:test');
const assert = require('node:assert');
const { PENDING_MS, nextRepeat, fromBridge, view, tap, tapped, settle } = require('../modes');

const NO_UI = { available: false, shuffle: false, repeat: 'off' };
const line = more => ({ type: 'state', active: true, app: 'apple-music-rust.exe', canNext: true, canPrev: true, ...more });
const NEITHER = { canShuffle: false, canRepeat: false, shuffle: null, repeat: null };
const HIDDEN = { shuffleAvailable: false, repeatAvailable: false, shuffle: false, repeat: 'off', shuffleVia: null, repeatVia: null };

test('repeat goes off, all, one and back to off', () => {
  assert.strictEqual(nextRepeat('off'), 'all');
  assert.strictEqual(nextRepeat('all'), 'one');
  assert.strictEqual(nextRepeat('one'), 'off');
  for (const odd of [undefined, null, '', 'track', 1]) assert.strictEqual(nextRepeat(odd), 'off');
});

test('a bridge line is read field by field', () => {
  assert.deepStrictEqual(fromBridge(line({ canShuffle: true, canRepeat: true, shuffle: true, repeat: 'one' })),
    { canShuffle: true, canRepeat: true, shuffle: true, repeat: 'one' });
  assert.deepStrictEqual(fromBridge(line({ canShuffle: true, canRepeat: false, shuffle: false, repeat: 'all' })),
    { canShuffle: true, canRepeat: false, shuffle: false, repeat: 'all' });
  assert.deepStrictEqual(fromBridge(line({ canShuffle: false, canRepeat: true, shuffle: null, repeat: 'off' })),
    { canShuffle: false, canRepeat: true, shuffle: null, repeat: 'off' });
});

test('a player that does not say is null, not off', () => {
  assert.deepStrictEqual(fromBridge(line({ canShuffle: true, canRepeat: true, shuffle: null, repeat: null })),
    { canShuffle: true, canRepeat: true, shuffle: null, repeat: null });
});

test('no player, an older bridge or an odd line offers neither', () => {
  assert.deepStrictEqual(fromBridge(null), NEITHER);
  assert.deepStrictEqual(fromBridge(undefined), NEITHER);
  assert.deepStrictEqual(fromBridge({ type: 'state', active: false }), NEITHER);
  // A line for no player says nothing about them, whatever else is on it.
  assert.deepStrictEqual(fromBridge({ type: 'state', active: false, canShuffle: true, shuffle: true, canRepeat: true, repeat: 'all' }), NEITHER);
  // A bridge from before shuffle and repeat: the fields are not there.
  assert.deepStrictEqual(fromBridge(line({})), NEITHER);
  // Only a real true counts, and only the three words.
  assert.deepStrictEqual(fromBridge(line({ canShuffle: 'true', canRepeat: 1, shuffle: 'on', repeat: 'Track' })), NEITHER);
});

test('Apple\'s app: both are offered through its window, whatever the media bridge says', () => {
  const ui = { available: true, shuffle: true, repeat: 'one' };
  const want = { shuffleAvailable: true, repeatAvailable: true, shuffle: true, repeat: 'one', shuffleVia: 'ui', repeatVia: 'ui' };
  assert.deepStrictEqual(view(ui, NEITHER), want);
  assert.deepStrictEqual(view(ui, { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' }), want);
  assert.deepStrictEqual(view(ui, null), want);
  // A tap that the media bridge never confirmed changes nothing either.
  assert.deepStrictEqual(view(ui, NEITHER, { shuffle: { value: false, until: 5000 } }), want);
  assert.deepStrictEqual(view({ available: true, shuffle: false, repeat: 'off' }, NEITHER),
    { ...want, shuffle: false, repeat: 'off' });
});

test('another player: what the media bridge offers, with what it says', () => {
  assert.deepStrictEqual(view(NO_UI, { canShuffle: true, canRepeat: true, shuffle: true, repeat: 'all' }),
    { shuffleAvailable: true, repeatAvailable: true, shuffle: true, repeat: 'all', shuffleVia: 'media', repeatVia: 'media' });
  assert.deepStrictEqual(view(NO_UI, { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'one' }),
    { shuffleAvailable: true, repeatAvailable: true, shuffle: false, repeat: 'one', shuffleVia: 'media', repeatVia: 'media' });
});

test('another player can offer one without the other', () => {
  assert.deepStrictEqual(view(NO_UI, { canShuffle: true, canRepeat: false, shuffle: true, repeat: 'all' }),
    { shuffleAvailable: true, repeatAvailable: false, shuffle: true, repeat: 'off', shuffleVia: 'media', repeatVia: null });
  assert.deepStrictEqual(view(NO_UI, { canShuffle: false, canRepeat: true, shuffle: true, repeat: 'all' }),
    { shuffleAvailable: false, repeatAvailable: true, shuffle: false, repeat: 'all', shuffleVia: null, repeatVia: 'media' });
});

test('a player that offers them but does not say is shown as off', () => {
  assert.deepStrictEqual(view(NO_UI, { canShuffle: true, canRepeat: true, shuffle: null, repeat: null }),
    { shuffleAvailable: true, repeatAvailable: true, shuffle: false, repeat: 'off', shuffleVia: 'media', repeatVia: 'media' });
});

test('neither way: nothing is offered', () => {
  assert.deepStrictEqual(view(NO_UI, NEITHER), HIDDEN);
  assert.deepStrictEqual(view(NO_UI, null), HIDDEN);
  assert.deepStrictEqual(view(null, null), HIDDEN);
  // What a player says counts for nothing when it can't be changed.
  assert.deepStrictEqual(view(NO_UI, { canShuffle: false, canRepeat: false, shuffle: true, repeat: 'all' }), HIDDEN);
  // What Apple's window said last counts for nothing once it is gone.
  assert.deepStrictEqual(view({ available: false, shuffle: true, repeat: 'one' }, NEITHER), HIDDEN);
});

test('a tap in Apple\'s app asks its window to toggle, as before', () => {
  const v = view({ available: true, shuffle: false, repeat: 'all' }, NEITHER);
  assert.deepStrictEqual(tap('shuffle', v), { via: 'ui', value: true, request: { cmd: 'shuffle' } });
  assert.deepStrictEqual(tap('repeat', v), { via: 'ui', value: 'one', request: { cmd: 'repeat' } });
  const on = view({ available: true, shuffle: true, repeat: 'one' }, NEITHER);
  assert.deepStrictEqual(tap('shuffle', on), { via: 'ui', value: false, request: { cmd: 'shuffle' } });
  assert.deepStrictEqual(tap('repeat', on), { via: 'ui', value: 'off', request: { cmd: 'repeat' } });
});

test('a tap for another player tells the media bridge what to change to', () => {
  const media = (shuffle, repeat) => view(NO_UI, { canShuffle: true, canRepeat: true, shuffle, repeat });
  assert.deepStrictEqual(tap('shuffle', media(false, 'off')), { via: 'media', value: true, command: 'shuffle on' });
  assert.deepStrictEqual(tap('shuffle', media(true, 'off')), { via: 'media', value: false, command: 'shuffle off' });
  assert.deepStrictEqual(tap('repeat', media(false, 'off')), { via: 'media', value: 'all', command: 'repeat all' });
  assert.deepStrictEqual(tap('repeat', media(false, 'all')), { via: 'media', value: 'one', command: 'repeat one' });
  assert.deepStrictEqual(tap('repeat', media(false, 'one')), { via: 'media', value: 'off', command: 'repeat off' });
  // A player that doesn't say counts as off.
  assert.deepStrictEqual(tap('shuffle', media(null, null)), { via: 'media', value: true, command: 'shuffle on' });
  assert.deepStrictEqual(tap('repeat', media(null, null)), { via: 'media', value: 'all', command: 'repeat all' });
});

test('every command is one the media bridge knows', () => {
  for (const shuffle of [true, false, null]) {
    for (const repeat of ['off', 'one', 'all', null]) {
      const v = view(NO_UI, { canShuffle: true, canRepeat: true, shuffle, repeat });
      assert.match(tap('shuffle', v).command, /^shuffle (on|off)$/);
      assert.match(tap('repeat', v).command, /^repeat (off|one|all)$/);
    }
  }
});

test('a tap on something that is not offered does nothing', () => {
  assert.strictEqual(tap('shuffle', HIDDEN), null);
  assert.strictEqual(tap('repeat', HIDDEN), null);
  const onlyShuffle = view(NO_UI, { canShuffle: true, canRepeat: false, shuffle: false, repeat: null });
  assert.strictEqual(tap('repeat', onlyShuffle), null);
  assert.deepStrictEqual(tap('shuffle', onlyShuffle), { via: 'media', value: true, command: 'shuffle on' });
  const onlyRepeat = view(NO_UI, { canShuffle: false, canRepeat: true, shuffle: null, repeat: 'off' });
  assert.strictEqual(tap('shuffle', onlyRepeat), null);
  // And there is nothing else to tap.
  assert.strictEqual(tap('favorite', view({ available: true, shuffle: false, repeat: 'off' }, NEITHER)), null);
});

test('a tap is shown until the media bridge confirms it', () => {
  const before = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  let pending = tapped({}, 'shuffle', true, 1000);
  assert.deepStrictEqual(pending, { shuffle: { value: true, until: 1000 + PENDING_MS } });
  // The bridge still says off: the widget shows the tap.
  pending = settle(pending, before, 1400);
  assert.strictEqual(view(NO_UI, before, pending).shuffle, true);
  assert.strictEqual(view(NO_UI, before, pending).repeat, 'off');
  // Then it says on: the tap is over, and the bridge is the truth.
  const after = { ...before, shuffle: true };
  pending = settle(pending, after, 1500);
  assert.deepStrictEqual(pending, {});
  assert.strictEqual(view(NO_UI, after, pending).shuffle, true);
});

test('a tap the player said no to is taken back when its time is up', () => {
  const media = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  let pending = tapped({}, 'repeat', 'all', 1000);
  pending = settle(pending, media, 1000 + PENDING_MS - 1);
  assert.strictEqual(view(NO_UI, media, pending).repeat, 'all');
  pending = settle(pending, media, 1000 + PENDING_MS);
  assert.deepStrictEqual(pending, {});
  assert.strictEqual(view(NO_UI, media, pending).repeat, 'off');
});

test('the next tap starts from the one before it, confirmed or not', () => {
  const media = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  let pending = {};
  let act = tap('repeat', view(NO_UI, media, pending));
  assert.strictEqual(act.command, 'repeat all');
  pending = tapped(pending, 'repeat', act.value, 1000);
  act = tap('repeat', view(NO_UI, media, pending));
  assert.strictEqual(act.command, 'repeat one');
  pending = tapped(pending, 'repeat', act.value, 1200);
  // The bridge confirms the first tap: the second is still what is shown.
  const all = { ...media, repeat: 'all' };
  pending = settle(pending, all, 1300);
  assert.strictEqual(view(NO_UI, all, pending).repeat, 'one');
  pending = settle(pending, { ...media, repeat: 'one' }, 1500);
  assert.deepStrictEqual(pending, {});
});

test('shuffle and repeat taps are kept apart', () => {
  const media = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  let pending = tapped(tapped({}, 'shuffle', true, 1000), 'repeat', 'all', 2000);
  const v = view(NO_UI, media, pending);
  assert.deepStrictEqual([v.shuffle, v.repeat], [true, 'all']);
  pending = settle(pending, { ...media, shuffle: true }, 2100);
  assert.deepStrictEqual(Object.keys(pending), ['repeat']);
  // The shuffle tap would have run out here; the repeat tap has a second left.
  pending = settle(tapped(tapped({}, 'shuffle', true, 1000), 'repeat', 'all', 2000), media, 1000 + PENDING_MS);
  assert.deepStrictEqual(Object.keys(pending), ['repeat']);
});

test('a tap is dropped when the player is gone or stops offering it', () => {
  const pending = tapped(tapped({}, 'shuffle', true, 1000), 'repeat', 'one', 1000);
  assert.deepStrictEqual(settle(pending, fromBridge({ type: 'state', active: false }), 1100), {});
  assert.deepStrictEqual(Object.keys(settle(pending, { canShuffle: false, canRepeat: true, shuffle: false, repeat: 'off' }, 1100)), ['repeat']);
  // And it is not shown in the meantime either.
  assert.deepStrictEqual(view(NO_UI, NEITHER, pending), HIDDEN);
});

test('settle and tapped leave what they are given alone', () => {
  const pending = Object.freeze({ shuffle: Object.freeze({ value: true, until: 4000 }) });
  const media = Object.freeze({ canShuffle: true, canRepeat: true, shuffle: true, repeat: 'off' });
  assert.deepStrictEqual(settle(pending, media, 1000), {});
  assert.deepStrictEqual(tapped(pending, 'repeat', 'all', 1000),
    { shuffle: { value: true, until: 4000 }, repeat: { value: 'all', until: 1000 + PENDING_MS } });
});
