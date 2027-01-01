'use strict';
// Pure logic only: nothing here starts a process or talks to a player.
const test = require('node:test');
const assert = require('node:assert');
const { DRIFT_S, timelineOf, moved } = require('../position');

const line = more => ({ type: 'state', active: true, status: 'Playing', position: 10, duration: 200, updatedAt: 1798720000000, ...more });

test('a line says where the track was and when the player set that', () => {
  assert.deepStrictEqual(timelineOf(line({})), { position: 10, updatedAt: 1798720000000 });
  assert.deepStrictEqual(timelineOf(line({ position: 0, updatedAt: 0 })), { position: 0, updatedAt: 0 });
});

test('a line without a player, a position or a time has no timeline', () => {
  assert.strictEqual(timelineOf(null), null);
  assert.strictEqual(timelineOf({ type: 'state', active: false }), null);
  assert.strictEqual(timelineOf(line({ updatedAt: undefined })), null);
  assert.strictEqual(timelineOf(line({ updatedAt: '1798720000000' })), null);
  assert.strictEqual(timelineOf(line({ position: null })), null);
  assert.strictEqual(timelineOf(line({ position: NaN })), null);
});

test('a line with the same timeline as the one before never moves the track', () => {
  const first = line({});
  // Two minutes on, shuffle is tapped: the line still says 10 s, as of the same moment.
  const second = line({ shuffle: true });
  assert.strictEqual(moved(second, timelineOf(first), 130), false);
  assert.strictEqual(moved(second, timelineOf(first), 10), false);
});

test('a line with a new timeline moves the track when it is far from the count', () => {
  const last = timelineOf(line({}));
  // A seek: another position, set at another time.
  assert.strictEqual(moved(line({ position: 90, updatedAt: 1798720030000 }), last, 40), true);
  assert.strictEqual(moved(line({ position: 5, updatedAt: 1798720030000 }), last, 40), true);
  // The player set the same position again later (back to where it was): that is news too.
  assert.strictEqual(moved(line({ updatedAt: 1798720030000 }), last, 40), true);
  // And the same moment with another position.
  assert.strictEqual(moved(line({ position: 90 }), last, 40), true);
});

test('a line with a new timeline close to the count leaves the widget counting', () => {
  const last = timelineOf(line({}));
  const at = position => line({ position, updatedAt: 1798720030000 });
  assert.strictEqual(moved(at(40), last, 40), false);
  assert.strictEqual(moved(at(40 + DRIFT_S), last, 40), false);
  assert.strictEqual(moved(at(40 - DRIFT_S), last, 40), false);
  assert.strictEqual(moved(at(40 + DRIFT_S + 0.01), last, 40), true);
  assert.strictEqual(moved(at(40 - DRIFT_S - 0.01), last, 40), true);
});

test('with no line before, or no time on either, the position alone decides as before', () => {
  assert.strictEqual(moved(line({}), null, 130), true);
  assert.strictEqual(moved(line({}), null, 10.5), false);
  // A bridge that doesn't say when: the same position twice is still compared with the count.
  const old = line({ updatedAt: undefined });
  assert.strictEqual(moved(old, timelineOf(old), 130), true);
  assert.strictEqual(moved(old, timelineOf(old), 11), false);
});
