'use strict';
// Pure logic only: nothing here starts a process or talks to a player.
const test = require('node:test');
const assert = require('node:assert');
const { PENDING_MS, nextRepeat, fromBridge, view, tap, tapped, settle, refusals, controller } = require('../modes');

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

// ---------- a quick second tap ----------

test('a second tap before the first has arrived is held until the bridge has said something else', () => {
  const off = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  const on = { ...off, shuffle: true };
  let pending = tapped({}, 'shuffle', true, 1000, off);
  assert.deepStrictEqual(pending, { shuffle: { value: true, until: 1000 + PENDING_MS } });
  // The second tap asks for off, which the bridge still says: only because the first has not arrived.
  pending = tapped(settle(pending, off, 1100), 'shuffle', false, 1100, off);
  assert.deepStrictEqual(pending, { shuffle: { value: false, until: 1100 + PENDING_MS, hold: true } });
  pending = settle(pending, off, 1200);
  assert.strictEqual(view(NO_UI, off, pending).shuffle, false);
  // The first tap arrives: the widget keeps showing the second.
  pending = settle(pending, on, 1300);
  assert.deepStrictEqual(pending, { shuffle: { value: false, until: 1100 + PENDING_MS } });
  assert.strictEqual(view(NO_UI, on, pending).shuffle, false);
  // The second arrives: over.
  pending = settle(pending, off, 1400);
  assert.deepStrictEqual(pending, {});
  assert.strictEqual(view(NO_UI, off, pending).shuffle, false);
});

test('a held tap is over when its time is up, and was not refused', () => {
  const off = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  let pending = tapped(tapped({}, 'shuffle', true, 1000, off), 'shuffle', false, 1100, off);
  assert.deepStrictEqual(Object.keys(settle(pending, off, 1100 + PENDING_MS - 1)), ['shuffle']);
  assert.deepStrictEqual(refusals(pending, off, 1100 + PENDING_MS), {});
  assert.deepStrictEqual(settle(pending, off, 1100 + PENDING_MS), {});
});

test('a tap is only held when an earlier one is waiting and the bridge says the same', () => {
  const off = { canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off' };
  // No earlier tap: the bridge saying the same means there is nothing to wait for.
  const lone = tapped({}, 'shuffle', false, 1000, off);
  assert.deepStrictEqual(lone, { shuffle: { value: false, until: 1000 + PENDING_MS } });
  assert.deepStrictEqual(settle(lone, off, 1001), {});
  // An earlier tap on the other button doesn't count.
  const other = tapped(tapped({}, 'repeat', 'all', 1000, off), 'shuffle', false, 1100, off);
  assert.strictEqual('hold' in other.shuffle, false);
  // An earlier tap, but the bridge says something else than this one asks for.
  const third = tapped(tapped({}, 'repeat', 'all', 1000, off), 'repeat', 'one', 1100, off);
  assert.strictEqual('hold' in third.repeat, false);
  // Repeat, three quick taps: the third asks for off again and is held.
  const round = tapped(third, 'repeat', 'off', 1200, off);
  assert.strictEqual(round.repeat.hold, true);
  assert.strictEqual(view(NO_UI, { ...off, repeat: 'all' }, settle(round, { ...off, repeat: 'all' }, 1300)).repeat, 'off');
});

// ---------- a player that says no ----------

test('a tap whose time is up without the player following was refused', () => {
  const media = { canShuffle: true, canRepeat: true, shuffle: null, repeat: 'off' };
  const pending = tapped(tapped({}, 'shuffle', true, 1000), 'repeat', 'all', 2000);
  assert.deepStrictEqual(refusals(pending, media, 1000 + PENDING_MS - 1), {});
  assert.deepStrictEqual(refusals(pending, media, 1000 + PENDING_MS), { shuffle: true });
  assert.deepStrictEqual(refusals(pending, media, 2000 + PENDING_MS), { shuffle: true, repeat: 'all' });
  // Followed in the end, or no longer offered: not refused.
  assert.deepStrictEqual(refusals(pending, { ...media, shuffle: true, repeat: 'all' }, 9000), {});
  assert.deepStrictEqual(refusals(pending, NEITHER, 9000), {});
  assert.deepStrictEqual(refusals({}, media, 9000), {});
});

test('a tap that would ask for what was just refused asks for the one after it', () => {
  const media = (shuffle, repeat) => view(NO_UI, { canShuffle: true, canRepeat: true, shuffle, repeat });
  assert.deepStrictEqual(tap('repeat', media(false, 'off'), { repeat: 'all' }), { via: 'media', value: 'one', command: 'repeat one' });
  assert.deepStrictEqual(tap('repeat', media(false, 'all'), { repeat: 'one' }), { via: 'media', value: 'off', command: 'repeat off' });
  assert.deepStrictEqual(tap('repeat', media(false, 'one'), { repeat: 'off' }), { via: 'media', value: 'all', command: 'repeat all' });
  // A player that never says whether shuffle is on: after "on" went unanswered, "off" is sent.
  assert.deepStrictEqual(tap('shuffle', media(null, 'off'), { shuffle: true }), { via: 'media', value: false, command: 'shuffle off' });
  assert.deepStrictEqual(tap('shuffle', media(true, 'off'), { shuffle: false }), { via: 'media', value: true, command: 'shuffle on' });
  // Something else was refused, or the other button: the tap is as always.
  assert.deepStrictEqual(tap('repeat', media(false, 'off'), { repeat: 'one' }).command, 'repeat all');
  assert.deepStrictEqual(tap('repeat', media(false, 'off'), { shuffle: true }).command, 'repeat all');
  assert.deepStrictEqual(tap('shuffle', media(false, 'off'), { repeat: 'all' }).command, 'shuffle on');
  // Apple's window toggles whatever was refused elsewhere.
  const apple = view({ available: true, shuffle: false, repeat: 'off' }, NEITHER);
  assert.deepStrictEqual(tap('repeat', apple, { repeat: 'all' }), { via: 'ui', value: 'all', request: { cmd: 'repeat' } });
});

// ---------- the controller: what the helper runs ----------
// A made-up clock, timer, bridges and widget. Nothing waits and nothing real is started.
function rig({ writable = true } = {}) {
  const r = { t: 1000, timers: [], media: [], ui: [], sent: [] };
  // As the helper starts out, with something of its own next to it.
  r.state = { title: 'kept', ui: false, shuffle: false, repeat: 'off', shuffleAvailable: false, repeatAvailable: false };
  r.ctl = controller({
    state: r.state,
    now: () => r.t,
    later: (fn, ms) => { r.timers.push({ at: r.t + ms, fn }); },
    sendMedia: cmd => { if (!writable) return false; r.media.push(cmd); return true; },
    sendUi: request => { r.ui.push(request); },
    broadcast: () => { r.sent.push({ ...r.state }); }
  });
  // Moves the clock on and runs the timers that are due.
  r.pass = ms => {
    r.t += ms;
    const due = r.timers.filter(x => x.at <= r.t);
    r.timers = r.timers.filter(x => x.at > r.t);
    for (const x of due) x.fn();
  };
  r.modes = () => [r.state.ui, r.state.shuffleAvailable, r.state.repeatAvailable, r.state.shuffle, r.state.repeat];
  return r;
}
const offers = more => line({ canShuffle: true, canRepeat: true, shuffle: false, repeat: 'off', ...more });

test('controller: a line that only changes shuffle or repeat is sent to the widget', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  assert.strictEqual(r.sent.length, 1);
  assert.deepStrictEqual(r.modes(), [false, true, true, false, 'off']);
  r.ctl.onMedia(offers({ shuffle: true }), () => false);
  assert.strictEqual(r.sent.length, 2);
  assert.strictEqual(r.sent[1].shuffle, true);
  r.ctl.onMedia(offers({ shuffle: true, repeat: 'one' }));   // no handling of its own
  assert.strictEqual(r.sent.length, 3);
  assert.strictEqual(r.sent[2].repeat, 'one');
  // The rest of the widget's state is left alone.
  assert.strictEqual(r.state.title, 'kept');
});

test('controller: a line that changes nothing is not sent', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.onMedia(offers({ title: 'Another' }), () => false);
  assert.strictEqual(r.sent.length, 1);
  // No player and nothing offered before either.
  const idle = rig();
  idle.ctl.onMedia({ type: 'state', active: false }, () => false);
  assert.strictEqual(idle.sent.length, 0);
});

test('controller: the caller\'s own handling sees shuffle and repeat, and is not sent twice', () => {
  const r = rig();
  let seen = null;
  r.ctl.onMedia(offers({ shuffle: true }), () => { seen = { ...r.state }; r.sent.push('caller'); return true; });
  assert.strictEqual(seen.shuffle, true);
  assert.strictEqual(seen.shuffleAvailable, true);
  assert.deepStrictEqual(r.sent, ['caller']);
  // It always runs, changed or not.
  let ran = 0;
  r.ctl.onMedia(offers({ shuffle: true }), () => { ran++; return false; });
  assert.strictEqual(ran, 1);
  assert.deepStrictEqual(r.sent, ['caller']);
});

test('controller: a tap for another player goes to the media bridge and shows at once', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('shuffle');
  assert.deepStrictEqual(r.media, ['shuffle on']);
  assert.deepStrictEqual(r.ui, []);
  assert.strictEqual(r.sent.length, 2);
  assert.strictEqual(r.sent[1].shuffle, true);
  // The bridge confirms: nothing new to show, and nothing is taken back later.
  r.pass(400);
  r.ctl.onMedia(offers({ shuffle: true }), () => false);
  r.pass(PENDING_MS + 100);
  assert.strictEqual(r.sent.length, 2);
  assert.strictEqual(r.state.shuffle, true);
});

test('controller: a tap the player does not follow is taken back by the timer', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('repeat');
  assert.deepStrictEqual(r.media, ['repeat all']);
  assert.strictEqual(r.state.repeat, 'all');
  assert.strictEqual(r.timers.length, 1);
  r.pass(PENDING_MS - 1);
  assert.strictEqual(r.state.repeat, 'all');
  assert.strictEqual(r.sent.length, 2);
  // No line comes from the bridge: only the timer can tell the widget.
  r.pass(100);
  assert.strictEqual(r.state.repeat, 'off');
  assert.strictEqual(r.sent.length, 3);
  assert.strictEqual(r.sent[2].repeat, 'off');
  assert.deepStrictEqual(r.timers, []);
});

test('controller: nothing happens when the media bridge cannot be written to', () => {
  const r = rig({ writable: false });
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('shuffle');
  r.ctl.tap('repeat');
  assert.deepStrictEqual(r.modes(), [false, true, true, false, 'off']);
  assert.strictEqual(r.sent.length, 1);
  assert.deepStrictEqual(r.timers, []);
});

test('controller: a tap on something not offered does nothing', () => {
  const r = rig();
  r.ctl.tap('shuffle');
  r.ctl.onMedia(offers({ canRepeat: false }), () => false);
  r.ctl.tap('repeat');
  r.ctl.tap('favorite');
  assert.deepStrictEqual([r.media, r.ui, r.timers], [[], [], []]);
  assert.strictEqual(r.sent.length, 1);
});

test('controller: Apple\'s app is asked through its window, and its answer is the truth', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.onUi({ type: 'ext', available: true, shuffle: false, repeat: 'all' }, () => false);
  assert.deepStrictEqual(r.modes(), [true, true, true, false, 'all']);
  assert.strictEqual(r.sent.length, 2);
  r.ctl.tap('shuffle');
  r.ctl.tap('repeat');
  assert.deepStrictEqual(r.ui, [{ cmd: 'shuffle' }, { cmd: 'repeat' }]);
  assert.deepStrictEqual(r.media, []);
  assert.deepStrictEqual(r.timers, []);
  assert.deepStrictEqual(r.modes(), [true, true, true, true, 'one']);
  assert.strictEqual(r.sent.length, 4);
  // The window says it went otherwise.
  r.ctl.onUi({ type: 'ext', available: true, shuffle: true, repeat: 'off' }, () => false);
  assert.deepStrictEqual(r.modes(), [true, true, true, true, 'off']);
  assert.strictEqual(r.sent.length, 5);
  // The same again, with the caller sending for its own reasons: once.
  r.ctl.onUi({ type: 'ext', available: true, shuffle: true, repeat: 'off' }, () => { r.sent.push('caller'); return true; });
  assert.strictEqual(r.sent.length, 6);
  r.ctl.onUi({ type: 'ext', available: true, shuffle: true, repeat: 'off' }, () => false);
  assert.strictEqual(r.sent.length, 6);
});

test('controller: when Apple\'s window is gone the widget is told, and the media bridge counts again', () => {
  const r = rig();
  r.ctl.onUi({ type: 'ext', available: true, shuffle: true, repeat: 'one' }, () => false);
  r.ctl.uiGone();
  assert.deepStrictEqual(r.modes(), [false, false, false, false, 'off']);
  assert.strictEqual(r.sent.length, 2);
  r.ctl.uiGone();   // told again even when nothing changed, as the helper always did
  assert.strictEqual(r.sent.length, 3);
  r.ctl.onUi({ type: 'ext', available: true, shuffle: true, repeat: 'one' }, () => false);
  r.ctl.onMedia(offers({ repeat: 'all' }), () => false);
  r.ctl.uiGone();
  assert.deepStrictEqual(r.modes(), [false, true, true, false, 'all']);
});

test('controller: a quick double tap on shuffle shows on, then off, and stays off', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('shuffle');
  r.pass(100);
  r.ctl.tap('shuffle');
  assert.deepStrictEqual(r.media, ['shuffle on', 'shuffle off']);
  r.pass(200);
  r.ctl.onMedia(offers({ shuffle: true }), () => false);    // the first tap arrives
  r.pass(200);
  r.ctl.onMedia(offers({ shuffle: false }), () => false);   // then the second
  r.pass(PENDING_MS + 200);
  assert.deepStrictEqual(r.sent.map(s => s.shuffle), [false, true, false]);
  // And the next tap is an ordinary one.
  r.ctl.tap('shuffle');
  assert.strictEqual(r.media.at(-1), 'shuffle on');
});

test('controller: a player that refuses one repeat mode does not keep every tap', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('repeat');
  r.pass(PENDING_MS + 50);
  assert.strictEqual(r.state.repeat, 'off');
  r.ctl.tap('repeat');                       // "all" was refused: on to "one"
  assert.deepStrictEqual(r.media, ['repeat all', 'repeat one']);
  assert.strictEqual(r.state.repeat, 'one');
  r.ctl.onMedia(offers({ repeat: 'one' }), () => false);
  r.pass(PENDING_MS + 50);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat off');
  r.ctl.onMedia(offers({ repeat: 'off' }), () => false);
  // Off is reached, and "all" is tried again the time after: it was refused once, not for good.
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat all');
});

test('controller: a refused mode in the middle of the cycle is stepped over to off', () => {
  const r = rig();
  r.ctl.onMedia(offers({ repeat: 'all' }), () => false);
  r.ctl.tap('repeat');                       // "one" is refused
  r.pass(PENDING_MS + 50);
  assert.strictEqual(r.state.repeat, 'all');
  r.ctl.tap('repeat');
  assert.deepStrictEqual(r.media, ['repeat one', 'repeat off']);
});

test('controller: a player that never says whether shuffle is on is sent on, then off, then on', () => {
  const r = rig();
  r.ctl.onMedia(offers({ shuffle: null }), () => false);
  for (let i = 0; i < 4; i++) { r.ctl.tap('shuffle'); r.pass(PENDING_MS + 50); }
  assert.deepStrictEqual(r.media, ['shuffle on', 'shuffle off', 'shuffle on', 'shuffle off']);
  assert.strictEqual(r.state.shuffle, false);
});

test('controller: a refusal is forgotten when the player changes it, stops offering it, or is another player', () => {
  const refuse = () => {
    const r = rig();
    r.ctl.onMedia(offers({}), () => false);
    r.ctl.tap('repeat');
    r.pass(PENDING_MS + 50);
    return r;
  };
  // Remembered as long as the lines say the same.
  let r = refuse();
  r.ctl.onMedia(offers({ title: 'Another' }), () => false);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat one');
  // The player changes repeat by itself and comes back to off.
  r = refuse();
  r.ctl.onMedia(offers({ repeat: 'one' }), () => false);
  r.ctl.onMedia(offers({ repeat: 'off' }), () => false);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat all');
  // It stops offering repeat, then offers it again.
  r = refuse();
  r.ctl.onMedia(offers({ canRepeat: false }), () => false);
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat all');
  // Another player.
  r = refuse();
  r.ctl.onMedia(offers({ app: 'another.exe' }), () => false);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat all');
  // The player goes and comes back.
  r = refuse();
  r.ctl.onMedia({ type: 'state', active: false }, () => false);
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat all');
  // Apple's window takes over and goes again.
  r = refuse();
  r.ctl.onUi({ type: 'ext', available: true, shuffle: false, repeat: 'off' }, () => false);
  r.ctl.uiGone();
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat all');
  // A change of shuffle says nothing about repeat.
  r = refuse();
  r.ctl.onMedia(offers({ shuffle: true }), () => false);
  r.ctl.tap('repeat');
  assert.strictEqual(r.media.at(-1), 'repeat one');
});

test('controller: a refusal steps over one tap only, so what was refused is tried again', () => {
  const r = rig();
  r.ctl.onMedia(offers({}), () => false);
  r.ctl.tap('shuffle');                      // "on" is refused
  r.pass(PENDING_MS + 50);
  assert.strictEqual(r.state.shuffle, false);
  r.ctl.tap('shuffle');
  r.pass(500);
  r.ctl.tap('shuffle');
  assert.deepStrictEqual(r.media, ['shuffle on', 'shuffle off', 'shuffle on']);
  assert.strictEqual(r.state.shuffle, true);
});
