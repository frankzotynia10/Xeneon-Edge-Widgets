'use strict';
// The star and the playlists of apple-music-rust (0.3.1 or newer), through the named pipe it opens for other programs:
// one JSON message per line (docs/LOCAL_CONTROL.md in its repo). The setting for it is off by default and the app may
// be closed, so this keeps trying quietly. What runs it is handed in by index.js, so tests can fake it.

const RETRY_MS = 5000;
// The app gives up on a command after 5 s and says "busy". Later than that nothing comes any more.
const ANSWER_MS = 8000;
// How long a tap on the star is shown after the app took it, when the app says nothing else.
const SETTLE_MS = 3000;
const MAX_SENT = 4096;                 // the app closes the connection on a longer line
const MAX_LINE = 4 * 1024 * 1024;      // what it sends: a long list of playlists fits many times
const PROTOCOL = 1;

const GONE = 'apple-music-rust is not connected';
const ERRORS = {
  not_playing: 'Another song is playing by now',
  not_a_song: 'This can\'t be a favorite',
  no_such_playlist: 'That playlist is not in apple-music-rust any more',
  busy: 'apple-music-rust took too long to respond'
};

// The app keeps only the letters and digits of the user name, as Rust's is_alphanumeric has them.
function pipePath(user) {
  return `\\\\.\\pipe\\apple-music-rust-control-${String(user || '').replace(/[^\p{Alphabetic}\p{N}]/gu, '')}`;
}

// Cuts what arrives into lines. Only whole lines are decoded, so a character split over two chunks stays whole.
function lineReader(onLine, tooLong) {
  let parts = [], size = 0;
  return chunk => {
    let from = 0;
    for (let end; (end = chunk.indexOf(10, from)) !== -1; from = end + 1) {
      const line = Buffer.concat([...parts, chunk.subarray(from, end)]);
      parts = []; size = 0;
      onLine(line.toString('utf8'));
    }
    if (from === chunk.length) return;
    parts.push(chunk.subarray(from));
    size += chunk.length - from;
    if (size > MAX_LINE) { parts = []; size = 0; tooLong(); }
  };
}

// The client.
//   connect(path)  net.connect
//   setTimeout, clearTimeout, log
//   changed()      called when connected() or favorite() may have changed
//   path           the pipe, pipePath() of this user
function rustApp({ connect, setTimeout, clearTimeout, log, changed, path = pipePath(process.env.USERNAME) }) {
  let socket = null, retry = null, stopped = false, oddProtocol = false, oddLine = false;
  let said = null;   // what the app last said: { song: id | null, favorite, can }. null while it is not connected
  let tap = null;    // a tap on the star the app has not confirmed: { song, value, taken }
  let seq = 0;
  const waiting = new Map();   // commands without an answer: id -> { done, timer }

  function dial() {
    retry = null;
    let s;
    try { s = connect(path); } catch { again(); return; }
    socket = s;
    s.on('data', lineReader(onLine, () => s.destroy()));
    s.on('error', () => {});   // 'close' comes after it
    s.on('close', () => {
      socket = null;
      const was = said;
      said = null;
      // A tap on the star that waits for its answer ends here too; one the app took is over before the next connection.
      for (const id of [...waiting.keys()]) finish(id, new Error(GONE));
      if (was && !stopped) { log('Lost the connection to apple-music-rust'); changed(); }
      again();
    });
  }
  function again() { if (!stopped) retry = setTimeout(dial, RETRY_MS); }

  // Any program can be behind the pipe, and an error in here would end the helper of all widgets. Said once: such lines
  // may come by the thousand.
  function onLine(line) {
    try { read(line); } catch (e) {
      if (!oddLine) log('A line from apple-music-rust went wrong, later ones are not logged:', e.message);
      oddLine = true;
    }
  }
  function read(line) {
    let msg;
    try { msg = JSON.parse(line); } catch { return; }
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 'state') onState(msg);
    else if (msg.type === 'answer') {
      if (msg.ok === true) return finish(msg.id, null, msg);
      const code = typeof msg.error === 'string' ? msg.error : typeof msg.error;   // an object may not turn into text
      finish(msg.id, new Error(Object.hasOwn(ERRORS, code) ? ERRORS[code] : `apple-music-rust said no (${code.slice(0, 60)})`));
    }
  }

  function onState(msg) {
    if (msg.protocol !== PROTOCOL) {
      if (!oddProtocol) log(`apple-music-rust speaks ${typeof msg.protocol === 'number' ? `version ${msg.protocol}` : 'an unknown version'} of its control channel, this helper only version ${PROTOCOL}`);
      oddProtocol = true;
      return;
    }
    // Connected from here on, not before: one program too many is let in and put out without a word.
    if (!said) log('Connected to apple-music-rust');
    const song = msg.song && typeof msg.song.id === 'string' ? msg.song.id : null;
    said = { song, favorite: msg.favourite === true, can: msg.can_favourite === true };
    // After the app took a tap, what it says next is how it is: also when Apple refused it.
    if (tap && (tap.taken || tap.song !== song)) tap = null;
    changed();
  }

  // Sends a command. `done(error, answer)` is called once.
  function ask(command, args, done) {
    if (!said) return done(new Error(GONE));
    const id = ++seq, line = JSON.stringify({ id, command, ...args }) + '\n';
    if (Buffer.byteLength(line) > MAX_SENT) return done(new Error('That is too long for apple-music-rust'));
    waiting.set(id, { done, timer: setTimeout(() => finish(id, new Error(ERRORS.busy)), ANSWER_MS) });
    socket.write(line);   // on a pipe that is just closing, 'close' answers it
  }
  function finish(id, error, answer) {
    const w = waiting.get(id);
    if (!w) return;
    waiting.delete(id); clearTimeout(w.timer);
    w.done(error, answer);
  }
  const asked = (command, args) => new Promise((resolve, reject) => ask(command, args, (e, answer) => (e ? reject(e) : resolve(answer))));

  // true | false | null: nothing plays, or it can't be a favorite
  function favorite() {
    if (!said || !said.can || said.song === null) return null;
    return tap ? tap.value : said.favorite;
  }

  return {
    start: dial,
    stop() {
      stopped = true;
      if (retry) clearTimeout(retry);
      if (socket) socket.destroy();
    },
    connected: () => !!said,
    favorite,
    // The star reacts right away; the app's answer corrects it.
    tapFavorite() {
      const now = favorite();
      if (now === null) return;
      const mine = tap = { song: said.song, value: !now, taken: false };
      const over = () => { if (tap === mine) { tap = null; changed(); } };
      changed();
      ask('set_favourite', { favourite: mine.value, song: mine.song }, e => {
        if (e) { log('Favorite failed:', e.message); return over(); }
        mine.taken = true;
        setTimeout(over, SETTLE_MS);
      });
    },
    // -> [{ id, name }]
    async playlists() {
      const { playlists } = await asked('playlists');
      return (Array.isArray(playlists) ? playlists : [])
        .filter(p => p && typeof p.id === 'string' && typeof p.name === 'string').map(({ id, name }) => ({ id, name }));
    },
    // Done when the app took it: loading the playlist comes after that.
    async play(playlist, shuffle) { await asked('play_playlist', { playlist, shuffle }); }
  };
}

module.exports = { RETRY_MS, ANSWER_MS, SETTLE_MS, MAX_SENT, MAX_LINE, pipePath, rustApp };
