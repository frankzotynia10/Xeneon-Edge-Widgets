// Runs in the widget's page before the widget's own script, only while make.js takes a picture.
// It stands in for the two things a picture can't have: the Edge helper's WebSocket and a clock that
// keeps moving. The widget's own code is not changed; it connects, asks and draws as it always does.
// make.js fills in the sample below: { now, ws: { port: sample data }, storage: { key: text } }.
(function () {
  'use strict';
  var shot = __SHOT__;

  // ---------- the clock stands still at the sample time ----------
  var RealDate = Date;
  window.Date = class extends RealDate {
    constructor(...args) { if (args.length) super(...args); else super(shot.now); }
    static now() { return shot.now; }
  };

  // ---------- what the widget itself would have saved earlier (the Timer keeps its countdown in localStorage) ----------
  try { for (var k in shot.storage || {}) localStorage.setItem(k, shot.storage[k]); } catch (e) { /* storage off */ }

  // ---------- the helper's WebSocket ----------
  // What each helper answers, by its port. `send` delivers a message to the widget.
  var answers = {
    // Discord: the channel browser's requests, answered the way the helper's reply() does.
    6789: function (msg, data, send) {
      if (!msg.rid) return;
      var out = msg.action === 'guilds' ? data.guilds : msg.action === 'channels' ? (data.channels[msg.guildId] || []) : undefined;
      send({ type: 'reply', rid: msg.rid, ok: true, data: out });
    },
    // Apple Music: visualizer bars while the widget asks for them ({ action: 'vis', on: true }).
    6790: function (msg, data, send, socket) {
      if (msg.action !== 'vis') return;
      clearInterval(socket.visTimer);
      if (msg.on) socket.visTimer = setInterval(function () { send({ type: 'vis', b: data.vis }); }, 60);
    },
    // App Launcher: the state for the apps the widget lists ({ action: 'config', ids }), like stateFor().
    6794: function (msg, data, send) {
      if (msg.action !== 'config') return;
      var apps = {};
      (msg.ids || []).forEach(function (id) { apps[id] = data.apps[id] || { missing: true }; });
      send({ type: 'state', state: { ready: true, apps: apps } });
    }
  };

  function FakeSocket(url) {
    var socket = this, port = (/:(\d+)/.exec(String(url)) || [])[1], data = (shot.ws || {})[port];
    socket.url = String(url); socket.readyState = 0;
    socket.onopen = socket.onmessage = socket.onclose = socket.onerror = null;
    function send(obj) {
      setTimeout(function () { if (socket.readyState === 1 && socket.onmessage) socket.onmessage({ data: JSON.stringify(obj) }); }, 0);
    }
    socket.send = function (text) {
      var msg; try { msg = JSON.parse(text); } catch (e) { return; }
      if (answers[port]) answers[port](msg, data, send, socket);
    };
    socket.close = function () {
      if (socket.readyState === 3) return;
      socket.readyState = 3; clearInterval(socket.visTimer);
      if (socket.onclose) socket.onclose({});
    };
    setTimeout(function () {
      // A helper there is no sample for is a helper that isn't running.
      if (!data) { socket.readyState = 3; if (socket.onerror) socket.onerror({}); if (socket.onclose) socket.onclose({}); return; }
      socket.readyState = 1;
      if (socket.onopen) socket.onopen({});
      // Every helper sends its state as soon as a widget connects.
      if (data.state) send({ type: 'state', state: data.state });
    }, 0);
  }
  FakeSocket.CONNECTING = 0; FakeSocket.OPEN = 1; FakeSocket.CLOSING = 2; FakeSocket.CLOSED = 3;
  window.WebSocket = FakeSocket;
})();
