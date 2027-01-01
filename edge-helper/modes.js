'use strict';
// Shuffle and repeat for the Apple Music widget: what the widget is told, and where a tap goes.
// There are two ways to a player's shuffle and repeat:
//   - "ui": Apple's own app, through its window (apple-music-edge/helper/uia.ps1). It toggles.
//   - "media": a player that offers them through Windows' media controls (the media bridge: edge-native smtc,
//     or smtc.ps1). It is told what to change to.
// Apple's app always goes the first way. Nothing here starts a process, a timer or reads a clock:
// apple-music-edge/helper/index.js hands those to controller(), which keeps what is known between taps and lines.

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
// `refused` is what the media bridge was last told without the player following, from refusals(): a tap that
// would ask for the same again asks for the one after it instead, so a player that says no to one of them
// doesn't keep every tap.
function tap(field, v, refused = {}) {
  if (field !== 'shuffle' && field !== 'repeat') return null;
  const via = v[field + 'Via'];
  if (!via) return null;
  const after = value => (field === 'shuffle' ? !value : nextRepeat(value));
  let value = after(v[field]);
  if (via === 'media' && Object.hasOwn(refused, field) && refused[field] === value) value = after(value);
  if (via === 'ui') return { via, value, request: { cmd: field } };
  const word = field === 'shuffle' ? (value ? 'on' : 'off') : value;
  return { via, value, command: `${field} ${word}` };
}

// Remembers a tap that went to the media bridge, so the widget shows it until the bridge confirms it.
// `media` is what the bridge says at the time of the tap. When an earlier tap is still waiting and the bridge
// says what this tap asks for, that is only because the earlier one has not arrived yet: the tap is held
// (`hold`) until the bridge has said something else, so a quick second tap isn't shown going back and forth.
function tapped(pending, field, value, now, media) {
  const entry = { value, until: now + PENDING_MS };
  if (pending[field] && media && media[field] === value) entry.hold = true;
  return { ...pending, [field]: entry };
}

// Drops the taps that are over: the media bridge says the same now, no longer offers it, or the time is up.
function settle(pending, media, now) {
  const offered = { shuffle: media.canShuffle, repeat: media.canRepeat };
  const left = {};
  for (const field of Object.keys(pending)) {
    const p = pending[field];
    if (!offered[field] || now >= p.until) continue;
    if (media[field] !== p.value) left[field] = p.hold ? { value: p.value, until: p.until } : p;
    else if (p.hold) left[field] = p;
  }
  return left;
}

// The taps whose time is up without the player following: { shuffle: value, repeat: value }, each only if so.
function refusals(pending, media, now) {
  const offered = { shuffle: media.canShuffle, repeat: media.canRepeat };
  const said = {};
  for (const field of Object.keys(pending)) {
    const p = pending[field];
    if (offered[field] && now >= p.until && media[field] !== p.value) said[field] = p.value;
  }
  return said;
}

// Keeps shuffle and repeat for the helper: what each side last said, the taps that wait, and what was refused.
//   state:     the object the widget is sent; its ui, shuffle, repeat, shuffleAvailable and repeatAvailable are
//              kept up to date here
//   now():     the time in ms
//   later(fn, ms): runs fn once after ms (setTimeout)
//   sendMedia(command): writes a line to the media bridge; true when it was written
//   sendUi(request):    asks uia.ps1
//   broadcast():        sends `state` to the widget
// onMedia and onUi take `rest`: the caller's own handling of the same line, run after shuffle and repeat are in
// `state`. It returns true when it has sent `state` itself; if not, and shuffle or repeat changed, it is sent here.
function controller({ state, now, later, sendMedia, sendUi, broadcast }) {
  let ui = { available: false, shuffle: false, repeat: 'off' };
  let media = fromBridge(null);
  let app = null;       // the player the media bridge is on
  let pending = {};
  let refused = {};

  function current() {
    const t = now();
    refused = { ...refused, ...refusals(pending, media, t) };
    pending = settle(pending, media, t);
    return view(ui, media, pending);
  }

  // Puts shuffle and repeat into `state`. True when something the widget shows changed.
  function apply() {
    const v = current();
    const next = { ui: ui.available, shuffle: v.shuffle, repeat: v.repeat, shuffleAvailable: v.shuffleAvailable, repeatAvailable: v.repeatAvailable };
    const changed = Object.keys(next).some(k => state[k] !== next[k]);
    Object.assign(state, next);
    return changed;
  }

  function report(rest) {
    const changed = apply();
    const sent = rest ? rest() === true : false;
    if (changed && !sent) broadcast();
  }

  return {
    // A state line of the media bridge.
    onMedia(line, rest) {
      current();   // what ran out is judged by what the bridge said until now
      const next = fromBridge(line);
      const nextApp = line && line.active ? line.app || '' : null;
      // A refusal is forgotten when the player is another one, offers something else or changed by itself.
      const can = { shuffle: 'canShuffle', repeat: 'canRepeat' };
      for (const field of Object.keys(can)) {
        if (nextApp !== app || next[can[field]] !== media[can[field]] || next[field] !== media[field]) {
          refused = Object.fromEntries(Object.entries(refused).filter(([k]) => k !== field));
        }
      }
      media = next; app = nextApp;
      report(rest);
    },
    // An 'ext' line of uia.ps1.
    onUi(msg, rest) {
      const available = !!msg.available;
      if (available !== ui.available) refused = {};
      ui = { available, shuffle: !!msg.shuffle, repeat: msg.repeat || 'off' };
      report(rest);
    },
    // uia.ps1 stopped: Apple's window says nothing until it is back.
    uiGone() {
      if (ui.available) refused = {};
      ui = { ...ui, available: false };
      apply(); broadcast();
    },
    // A tap on shuffle or repeat in the widget. The button reacts right away; the player's answer corrects it.
    tap(field) {
      const act = tap(field, current(), refused);
      if (!act) return;
      if (act.via === 'ui') {
        ui = { ...ui, [field]: act.value };
        apply(); broadcast();
        sendUi(act.request);
        return;
      }
      if (!sendMedia(act.command)) return;
      refused = Object.fromEntries(Object.entries(refused).filter(([k]) => k !== field));
      pending = tapped(pending, field, act.value, now(), media);
      apply(); broadcast();
      // A player that said no sends nothing: then the tap is taken back.
      later(() => { if (apply()) broadcast(); }, PENDING_MS + 50);
    }
  };
}

module.exports = { PENDING_MS, nextRepeat, fromBridge, view, tap, tapped, settle, refusals, controller };
