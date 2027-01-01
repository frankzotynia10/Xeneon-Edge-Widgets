// Keeps the dashboard in front of the taskbar, which is always-on-top too and puts itself first when it's used or
// Explorer restarts. So the dashboard goes in front again every half second. moveTop() doesn't take the focus.
// The Edge sleep cover (edge-helper/system.js) is another always-on-top window on the same screen, and one that has to
// cover the dashboard. So each time the helper is asked first, and while the cover is on the dashboard isn't
// always-on-top at all. Only leaving out moveTop() would not do: when the cover comes on just after the helper's answer,
// the dashboard is in front of it once more, and would stay there.
'use strict';
const http = require('http');

const EVERY = 500, ANSWER_WITHIN = 400;
// How long the cover counts as on after the last time the helper said so, when it doesn't answer: a busy PC must not
// bring the dashboard back for a moment. Without the helper there is no cover, so it can't be for long.
const TRUST = 3000;

// Asks the helper whether the cover is on: done(true), done(false), or done(null) when it doesn't say.
function coverIsOn(done, port = 6792) {
  let told = false;
  const tell = on => { if (!told) { told = true; clearTimeout(late); req.destroy(); done(on); } };
  const req = http.get({ host: '127.0.0.1', port, path: '/sleep/status' }, res => {
    let body = '';
    res.setEncoding('utf8');
    res.on('data', s => { body += s; if (body.length > 1000) tell(null); });
    res.on('end', () => { let on = null; try { const { sleeping } = JSON.parse(body); if (typeof sleeping === 'boolean') on = sleeping; } catch { /* not the helper */ } tell(on); });
    res.on('error', () => tell(null));
  });
  req.on('error', () => tell(null));
  const late = setTimeout(() => tell(null), ANSWER_WITHIN);
}

// `window`: gives the dashboard's window, or null. Returns what to call every EVERY ms.
function stayInFront({ window, asks = coverIsOn, now = Date.now }) {
  let seen = -Infinity;
  return () => asks(on => {
    if (on) seen = now();
    const asleep = on === null ? now() - seen < TRUST : on;
    const win = window();
    // moveTop() would show a hidden window, and it is hidden while the Edge is unplugged.
    if (!win || win.isDestroyed() || !win.isVisible()) return;
    if (asleep) { if (win.isAlwaysOnTop()) win.setAlwaysOnTop(false); return; }
    if (!win.isAlwaysOnTop()) win.setAlwaysOnTop(true, 'screen-saver');
    win.moveTop();
  });
}

module.exports = { stayInFront, coverIsOn, EVERY };
