'use strict';
// Shuffle and repeat for the Apple Music widget: what the widget is told, and where a tap goes.
// There are two ways to a player's shuffle and repeat:
//   - "ui": Apple's own app, through its window (apple-music-edge/helper/uia.ps1). It toggles.
//   - "media": a player that offers them through Windows' media controls (the media bridge: edge-native smtc,
//     or smtc.ps1). It is told what to change to.
// Apple's app always goes the first way. Nothing here starts a process, keeps state or reads a clock:
// apple-music-edge/helper/index.js hands everything in.

const REPEATS = ['off', 'all', 'one'];
// How long a tap is shown before the media bridge has confirmed it. After that the widget shows what the
// bridge says again, so a player that said no doesn't leave the button in the wrong state.
const PENDING_MS = 3000;

// A tap on repeat goes off -> all -> one -> off, as in Apple's app.
function nextRepeat(repeat) {
  return { off: 'all', all: 'one', one: 'off' }[repeat] || 'off';
}

// What a state line of the media bridge says about shuffle and repeat. A line without a player, or from a
// bridge that doesn't know about them yet, offers neither.
//   -> { canShuffle, canRepeat, shuffle: true | false | null, repeat: 'off' | 'one' | 'all' | null }
// null: the player doesn't say.
function fromBridge(line) {
  const s = line && line.active ? line : {};
  return {
    canShuffle: s.canShuffle === true,
    canRepeat: s.canRepeat === true,
    shuffle: typeof s.shuffle === 'boolean' ? s.shuffle : null,
    repeat: REPEATS.includes(s.repeat) ? s.repeat : null
  };
}

// What the widget is told, and which way a tap goes.
//   ui:      what uia.ps1 last said: { available, shuffle, repeat }
//   media:   fromBridge() of the media bridge's last state line
//   pending: taps the media bridge has not confirmed yet, from tapped() and settle()
//   -> { shuffleAvailable, repeatAvailable, shuffle, repeat, shuffleVia, repeatVia }
// shuffleVia and repeatVia are 'ui', 'media' or null (not offered).
function view(ui, media, pending = {}) {
  if (ui && ui.available) {
    return {
      shuffleAvailable: true, repeatAvailable: true,
      shuffle: !!ui.shuffle, repeat: REPEATS.includes(ui.repeat) ? ui.repeat : 'off',
      shuffleVia: 'ui', repeatVia: 'ui'
    };
  }
  const m = media || fromBridge(null);
  const shown = (field, offered, fallback) => {
    if (!offered) return fallback;
    if (pending[field]) return pending[field].value;
    return m[field] === null ? fallback : m[field];   // a player that doesn't say is shown as off
  };
  return {
    shuffleAvailable: m.canShuffle, repeatAvailable: m.canRepeat,
    shuffle: shown('shuffle', m.canShuffle, false), repeat: shown('repeat', m.canRepeat, 'off'),
    shuffleVia: m.canShuffle ? 'media' : null, repeatVia: m.canRepeat ? 'media' : null
  };
}

// What a tap on the shuffle or the repeat button does. `field` is 'shuffle' or 'repeat', `v` is view().
//   -> null                                     not offered: nothing happens
//   -> { via: 'ui', value, request }            `request` goes to uia.ps1
//   -> { via: 'media', value, command }         `command` is a line for the media bridge
// `value` is what the widget shows from then on. The media bridge is told the value itself, never "the other
// one", so a line that arrives twice or late can't flip it back.
function tap(field, v) {
  if (field !== 'shuffle' && field !== 'repeat') return null;
  const via = v[field + 'Via'];
  if (!via) return null;
  const value = field === 'shuffle' ? !v.shuffle : nextRepeat(v.repeat);
  if (via === 'ui') return { via, value, request: { cmd: field } };
  const word = field === 'shuffle' ? (value ? 'on' : 'off') : value;
  return { via, value, command: `${field} ${word}` };
}

// Remembers a tap that went to the media bridge, so the widget shows it until the bridge confirms it.
function tapped(pending, field, value, now) {
  return { ...pending, [field]: { value, until: now + PENDING_MS } };
}

// Drops the taps that are over: the media bridge says the same now, no longer offers it, or the time is up.
function settle(pending, media, now) {
  const offered = { shuffle: media.canShuffle, repeat: media.canRepeat };
  const left = {};
  for (const field of Object.keys(pending)) {
    const p = pending[field];
    if (offered[field] && media[field] !== p.value && now < p.until) left[field] = p;
  }
  return left;
}

module.exports = { PENDING_MS, nextRepeat, fromBridge, view, tap, tapped, settle };
