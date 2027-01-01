// Made-up data for the README screenshots (make.js). Nothing here is real: the people, servers, songs,
// messages, meetings and readings are invented, and the pictures (avatars, album art, app icons) are
// drawn below as plain shapes.
// Every object has the shape the widget really receives. The file and function it is copied from is
// named above each one, so the two can be compared.
'use strict';
const crypto = require('crypto');

// The clock the widgets see while a picture is taken (a Tuesday morning), so the pictures come out
// the same on every run. Local time, whatever time zone this PC is in.
const NOW = new Date(2026, 5, 16, 10, 24, 0).getTime();
const MIN = 60e3, HOUR = 3600e3, DAY = 86400e3;
const at = (h, m = 0, day = 0) => new Date(2026, 5, 16 + day, h, m, 0);
const pad = n => String(n).padStart(2, '0');
const ymd = d => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

// ---------- pictures ----------
const svgUri = svg => 'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
const gradient = (a, b) => `<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs>`;
// An avatar: two colours and a shape.
const SHAPES = {
  circle: '<circle cx="64" cy="64" r="26" fill="#fff" fill-opacity=".85"/>',
  triangle: '<path d="M64 34 96 90H32z" fill="#fff" fill-opacity=".85"/>',
  square: '<rect x="40" y="40" width="48" height="48" rx="8" fill="#fff" fill-opacity=".85"/>',
  ring: '<circle cx="64" cy="64" r="24" fill="none" stroke="#fff" stroke-opacity=".85" stroke-width="12"/>',
  diamond: '<path d="M64 30 98 64 64 98 30 64z" fill="#fff" fill-opacity=".85"/>',
};
const avatar = (a, b, shape) => svgUri(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">${gradient(a, b)}<rect width="128" height="128" fill="url(#g)"/>${SHAPES[shape]}</svg>`);
const ALBUM_ART = svgUri(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 600">${gradient('#ff7a59', '#5b2a86')}<rect width="600" height="600" fill="url(#g)"/>` +
  '<circle cx="300" cy="330" r="190" fill="#ffd27a" fill-opacity=".9"/><path d="M0 420 150 300 290 410 420 280 600 430V600H0z" fill="#2b1447" fill-opacity=".85"/>' +
  '<path d="M0 500 200 400 380 490 600 390V600H0z" fill="#170a2b"/></svg>');
// An app icon: a rounded square with a simple white drawing.
const GLYPHS = {
  browser: '<circle cx="48" cy="48" r="22" fill="none" stroke="#fff" stroke-width="6"/><path d="M26 48h44M48 26c-14 14-14 30 0 44M48 26c14 14 14 30 0 44" fill="none" stroke="#fff" stroke-width="5"/>',
  mail: '<rect x="22" y="30" width="52" height="36" rx="6" fill="none" stroke="#fff" stroke-width="6"/><path d="m24 34 24 18 24-18" fill="none" stroke="#fff" stroke-width="6"/>',
  music: '<path d="M40 64V32l28-6v32" fill="none" stroke="#fff" stroke-width="6" stroke-linejoin="round"/><circle cx="33" cy="64" r="8" fill="#fff"/><circle cx="61" cy="58" r="8" fill="#fff"/>',
  chat: '<path d="M24 28h48a6 6 0 0 1 6 6v24a6 6 0 0 1-6 6H44L30 76V64h-6a6 6 0 0 1-6-6V34a6 6 0 0 1 6-6z" fill="#fff"/>',
  terminal: '<path d="m26 34 16 14-16 14" fill="none" stroke="#fff" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"/><path d="M48 64h22" stroke="#fff" stroke-width="7" stroke-linecap="round"/>',
  notes: '<rect x="28" y="22" width="40" height="52" rx="6" fill="#fff"/><path d="M36 38h24M36 48h24M36 58h14" stroke="#000" stroke-opacity=".45" stroke-width="4" stroke-linecap="round"/>',
  photos: '<rect x="20" y="26" width="56" height="44" rx="6" fill="none" stroke="#fff" stroke-width="6"/><path d="m24 64 16-18 12 12 8-8 14 14" fill="none" stroke="#fff" stroke-width="5" stroke-linejoin="round"/><circle cx="60" cy="40" r="5" fill="#fff"/>',
  calculator: '<rect x="28" y="20" width="40" height="56" rx="6" fill="none" stroke="#fff" stroke-width="6"/><rect x="36" y="28" width="24" height="12" rx="2" fill="#fff"/><g fill="#fff"><circle cx="40" cy="52" r="3.5"/><circle cx="56" cy="52" r="3.5"/><circle cx="40" cy="64" r="3.5"/><circle cx="56" cy="64" r="3.5"/></g>',
};
const appIcon = (a, b, glyph) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96">${gradient(a, b)}<rect x="4" y="4" width="88" height="88" rx="20" fill="url(#g)"/>${GLYPHS[glyph]}</svg>`;

// ---------- Discord (discord-edge/helper/index.js: `state`, upsertMember, brief, listGuilds, listChannels, onNotification) ----------
const PEOPLE = {
  alex: { id: '1001', name: 'Alex', avatar: avatar('#5865f2', '#9b59ff', 'circle') },
  casey: { id: '1002', name: 'Casey', avatar: avatar('#23a55a', '#0e7c86', 'triangle') },
  jordan: { id: '1003', name: 'Jordan', avatar: avatar('#f0b232', '#e8590c', 'square') },
  // A picture that doesn't load (make.js answers 404), so the widget shows the initial instead.
  riley: { id: '1004', name: 'Riley', avatar: '{{dash}}/missing-avatar.png' },
  sam: { id: '1005', name: 'Sam', avatar: avatar('#eb459e', '#7b2cbf', 'ring') },
  morgan: { id: '1006', name: 'Morgan', avatar: avatar('#00a8fc', '#3b5bdb', 'diamond') },
  taylor: { id: '1007', name: 'Taylor', avatar: avatar('#f23f42', '#a61e4d', 'circle') },
};
const member = (p, extra) => ({ ...p, mute: false, deaf: false, stream: false, volume: 100, localMute: false, speaking: false, ...extra });
const brief = p => ({ id: p.id, name: p.name, avatar: p.avatar });
const discord = {
  state: {
    status: 'ready', message: '',
    channel: { id: '2001', name: 'Lounge', guild: 'Sample Server' },
    self: { id: PEOPLE.alex.id, mute: false, deaf: false, live: false },
    // You first, then by name, as snapshot() sorts them.
    members: [member(PEOPLE.alex), member(PEOPLE.casey, { volume: 60 }), member(PEOPLE.jordan, { mute: true }), member(PEOPLE.riley), member(PEOPLE.sam, { speaking: true })],
    pins: [
      { id: '2001', type: 'voice', name: 'Lounge', guild: 'Sample Server', guildId: '3001', members: [PEOPLE.alex, PEOPLE.casey, PEOPLE.jordan, PEOPLE.riley, PEOPLE.sam].map(brief) },
      { id: '2002', type: 'voice', name: 'Game night', guild: 'Sample Server', guildId: '3001', members: [PEOPLE.morgan, PEOPLE.taylor].map(brief) },
      { id: '2003', type: 'voice', name: 'Quiet room', guild: 'Book club', guildId: '3002', members: [] },
    ],
    alerts: [
      { id: '4001', title: 'Sam (#general, Sample Server)', body: '@Alex are you joining tonight?', icon: PEOPLE.sam.avatar, author: 'Sam', channelId: '2101', channel: 'general', guild: 'Sample Server', dm: false, mention: true, ts: NOW - 3 * MIN },
      { id: '4002', title: 'Morgan', body: 'Sent you the notes from Sunday.', icon: PEOPLE.morgan.avatar, author: 'Morgan', channelId: '2201', channel: '', guild: '', dm: true, mention: true, ts: NOW - 18 * MIN },
      { id: '4003', title: 'Taylor (#general, Sample Server)', body: 'New map rotation is up.', icon: PEOPLE.taylor.avatar, author: 'Taylor', channelId: '2101', channel: 'general', guild: 'Sample Server', dm: false, mention: false, ts: NOW - 47 * MIN },
      { id: '4004', title: 'Casey (#reading, Book club)', body: 'Chapter 9 for next week.', icon: PEOPLE.casey.avatar, author: 'Casey', channelId: '2102', channel: 'reading', guild: 'Book club', dm: false, mention: false, ts: NOW - 2 * HOUR },
    ],
    alertsEnabled: true,
  },
  // The answers to the channel browser's { action: 'guilds' } and { action: 'channels', guildId } requests.
  guilds: [{ id: '3001', name: 'Sample Server', icon: null }, { id: '3002', name: 'Book club', icon: null }, { id: '3003', name: 'Weekend riders', icon: null }],
  channels: {
    3001: [
      { id: '2001', name: 'Lounge', type: 'voice', guildId: '3001', members: [PEOPLE.alex, PEOPLE.casey, PEOPLE.jordan, PEOPLE.riley, PEOPLE.sam].map(brief), pinned: true },
      { id: '2002', name: 'Game night', type: 'voice', guildId: '3001', members: [PEOPLE.morgan, PEOPLE.taylor].map(brief), pinned: true },
      { id: '2004', name: 'AFK', type: 'voice', guildId: '3001', members: [], pinned: false },
    ],
  },
};

// ---------- Apple Music (apple-music-edge/helper/index.js: `state`; the visualizer line from onAudioLine) ----------
const music = {
  state: {
    status: 'ready', title: 'Sample Song', artist: 'The Example Band', album: 'Demo Album', playing: true,
    canNext: true, canPrev: true, position: 83, duration: 231, positionAt: NOW, trackKey: 'sample-song|the-example-band',
    art: ALBUM_ART, ui: true, shuffle: false, repeat: 'off', favorite: true, volume: 0.7, muted: false, volumeAvailable: true,
  },
  // { type: 'vis', b }: one character per bar (48 bars), '0' to 'o' for 0 to 63.
  vis: Array.from({ length: 48 }, (_, i) => String.fromCharCode(48 + Math.round(63 * Math.min(1, Math.max(0.06,
    (0.34 + 0.3 * Math.sin(i * 0.55) + 0.22 * Math.sin(i * 1.7 + 1)) * (1 - i / 80)))))).join(''),
};

// ---------- Notifications (notifications-edge/helper/index.js: poll() -> `state`, parseToast) ----------
const note = (id, app, appName, minutesAgo, title, subject, preview, image = null) =>
  ({ id: String(id), app, appName, ts: NOW - minutesAgo * MIN, title, subject, preview, body: [subject, preview].filter(Boolean).join(' · '), image });
const APPS = { outlook: 'Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows', teams: 'MSTeams_8wekyb3d8bbwe!MSTeams', discord: 'com.squirrel.Discord.Discord', slack: 'com.squirrel.slack.slack' };
const notificationItems = [
  note(501, APPS.teams, 'Microsoft Teams', 2, 'Jordan', '', 'Can you look at the draft when you have a minute?', PEOPLE.jordan.avatar),
  note(502, APPS.outlook, 'Outlook', 9, 'Sam Example', 'Team sync moved to 3 pm', 'The room is booked until then, so we start a bit later. Same link.'),
  note(503, APPS.discord, 'Discord', 26, 'Riley (#general, Sample Server)', '', 'Game night at 8?'),
  note(504, APPS.outlook, 'Outlook', 71, 'Casey Example', 'Budget sheet for review', 'Numbers for the second quarter are in. Tell me if anything looks off.'),
  note(505, APPS.teams, 'Microsoft Teams', 185, 'Morgan', '', 'Thanks, that fixed it.', PEOPLE.morgan.avatar),
];
const notifications = {
  state: {
    status: 'ready', message: '', items: notificationItems,
    apps: [
      { id: APPS.teams, name: 'Microsoft Teams', enabled: true, count: 2, last: NOW - 2 * MIN },
      { id: APPS.outlook, name: 'Outlook', enabled: true, count: 2, last: NOW - 9 * MIN },
      { id: APPS.discord, name: 'Discord', enabled: true, count: 1, last: NOW - 26 * MIN },
      { id: APPS.slack, name: 'Slack', enabled: false, count: 0, last: 0 },
    ],
  },
};

// ---------- Teams (teams-edge/helper/index.js: `state`; teams-edge/helper/graph.js: publicState, toEvent) ----------
const event = (id, subject, start, end, extra) => ({ id: 'acct1:' + id, account: 'acct1', kind: 'work', subject, start: start.toISOString(), end: end.toISOString(),
  allDay: false, location: '', showAs: 'busy', joinable: false, tentative: false, ...extra });
const teams = {
  state: {
    status: 'connected', source: 'api', title: '', paired: true,
    meeting: { isInMeeting: true, isMuted: false, isVideoOn: true, isHandRaised: false, isBackgroundBlurred: true, isSharing: false, isRecordingOn: true, hasUnreadMessages: true },
    perms: { canToggleMute: true, canToggleVideo: true, canToggleHand: true, canToggleBlur: true, canLeave: true, canReact: true, canToggleShareTray: true, canToggleChat: true, canStopSharing: false, canPair: false },
    lastError: '',
    calendar: {
      configured: true,
      accounts: [{ id: 'acct1', name: 'Alex Example', email: 'alex@example.com', kind: 'work', error: '' }],
      events: [
        { id: 'acct1:e0', account: 'acct1', kind: 'work', subject: 'Release day', start: ymd(at(0)), end: ymd(at(0, 0, 1)), allDay: true, location: '', showAs: 'free', joinable: false, tentative: false },
        event('e1', 'Team sync', at(10, 0), at(10, 30), { joinable: true }),
        event('e2', 'Design review', at(11, 0), at(11, 45), { joinable: true }),
        event('e3', 'Lunch with Sam', at(12, 30), at(13, 15), { location: 'Kitchen' }),
        event('e4', 'Planning', at(14, 0), at(15, 0), { joinable: true, tentative: true }),
        event('e5', 'Demo run-through', at(16, 0), at(16, 30), { joinable: true }),
        event('e6', 'Stand-up', at(9, 30, 1), at(9, 45, 1), { joinable: true }),
      ],
      signIn: null, error: '', updatedAt: NOW - MIN,
    },
  },
};

// ---------- App Launcher (launcher-edge/helper/index.js: stateFor, iconKey; GET /icon/<key>.png) ----------
const iconKey = id => crypto.createHash('sha1').update(String(id).toLowerCase()).digest('hex').slice(0, 16);
const LAUNCHER_APPS = [
  ['sample.browser', 'Browser', '#3b82f6', '#1d4ed8', true], ['sample.mail', 'Mail', '#0ea5e9', '#0369a1', true], ['sample.music', 'Music', '#fb7185', '#be123c', true],
  ['sample.chat', 'Chat', '#8b5cf6', '#5b21b6', false], ['sample.terminal', 'Terminal', '#475569', '#0f172a', true], ['sample.notes', 'Notes', '#f59e0b', '#b45309', false],
  ['sample.photos', 'Photos', '#10b981', '#047857', false], ['sample.calculator', 'Calculator', '#64748b', '#334155', false],
];
const launcher = {
  ids: LAUNCHER_APPS.map(a => a[0]),
  // What stateFor() gives for each id; `icon` is a path on the helper (http://localhost:6794).
  apps: Object.fromEntries(LAUNCHER_APPS.map(([id, name, , , running]) => [id, { name, icon: `/icon/${iconKey(id)}.png`, running }])),
  // key -> the picture make.js serves for that path.
  icons: Object.fromEntries(LAUNCHER_APPS.map(([id, , a, b]) => [iconKey(id), appIcon(a, b, id.split('.')[1])])),
};

// ---------- Claude (claude-edge/helper/index.js: snapshot) ----------
const claude = {
  now: NOW,
  sessions: [
    { id: 'a1b2c3d4', project: 'web-shop', title: 'Fix checkout rounding', account: '', state: 'waiting', since: NOW - 2 * MIN, task: 'Fix the rounding bug in the checkout totals', message: 'Needs your OK', context: 62 },
    { id: 'b2c3d4e5', project: 'api-server', title: '', account: '', state: 'working', since: NOW - 7 * MIN, task: 'Add paging to the orders endpoint', message: 'Add paging to the orders endpoint', context: 38,
      steps: { done: 3, total: 7, now: 'Write the paging tests' },
      agents: [{ name: 'Explore', doing: 'Find every caller of listOrders', since: NOW - 4 * MIN }, { name: 'test-runner', doing: 'Run the API tests', since: NOW - 90e3 }] },
    { id: 'c3d4e5f6', project: 'docs-site', title: 'Rewrite the install guide', account: 'tower', state: 'working', since: NOW - 16 * MIN, task: 'Rewrite the install guide', message: 'Shorten the troubleshooting section', context: 84 },
    { id: 'd4e5f6a7', project: 'notes-app', title: 'Dark mode', account: '', state: 'done', since: NOW - 31 * MIN, task: 'Add a dark mode', message: '', context: 47 },
    { id: 'e5f6a7b8', project: 'scripts', title: '', account: '', state: 'idle', since: NOW - 2 * HOUR - 5 * MIN, task: 'Tidy the backup script', message: '' },
  ],
  limits: [{ account: '', windows: [{ kind: 'five_hour', percent: 42, resetsAt: NOW + 2 * HOUR + 13 * MIN }, { kind: 'seven_day', percent: 68, resetsAt: NOW + 3 * DAY + 4 * HOUR }] }],
};

// ---------- Homelab (homelab-edge/helper/index.js: round() -> `state`, viaApi / parse) ----------
const GB = 1024 ** 3, TB = 1e12;
const homelab = {
  servers: [
    { name: 'tower', via: 'api', ping: 1, online: true, cpu: 23, mem: { total: 64 * GB, used: 27.4 * GB }, uptime: 12 * 86400,
      array: { state: 'STARTED', problems: 0, total: 48 * TB, used: 31.2 * TB },
      docker: { total: 24, running: 22, stopped: ['backup', 'test-db'], unhealthy: [] }, updated: NOW },
    { name: 'nas', via: 'ssh', ping: 2, online: true, cpu: 61, mem: { total: 32 * GB, used: 25.1 * GB }, uptime: 41 * 86400,
      array: { state: 'STARTED', problems: 0, check: { pct: 37, action: 'check' }, total: 24 * TB, used: 19.6 * TB },
      docker: { total: 9, running: 9, stopped: [], unhealthy: ['media-index'] }, updated: NOW },
  ],
  pings: [{ name: 'Internet', ms: 14 }, { name: 'Router', ms: 1 }],
  configured: true, updated: NOW,
};

// ---------- Weather (the two Open-Meteo answers weather-edge/widget/index.html asks for: place() and refresh()) ----------
const hourTimes = Array.from({ length: 7 * 24 }, (_, i) => new Date(2026, 5, 16, i));
const DAY_CODES = [2, 1, 61, 3, 0, 95, 2], DAY_HI = [78, 81, 69, 72, 80, 75, 77], DAY_LO = [61, 63, 58, 57, 60, 62, 59], DAY_RAIN = [10, 5, 80, 30, 0, 65, 15];
const weather = {
  place: 'Chicago',
  geocode: { results: [{ id: 1, name: 'Chicago', latitude: 41.85, longitude: -87.65, country_code: 'US', country: 'United States', admin1: 'Illinois' }] },
  forecast: {
    latitude: 41.85, longitude: -87.65, timezone: 'America/Chicago',
    current: { time: `${ymd(at(10))}T10:15`, temperature_2m: 74.2, apparent_temperature: 75.6, weather_code: 2, is_day: 1, wind_speed_10m: 9.4, relative_humidity_2m: 48 },
    hourly: {
      time: hourTimes.map(d => `${ymd(d)}T${pad(d.getHours())}:00`),
      temperature_2m: hourTimes.map((d, i) => { const day = Math.floor(i / 24), mid = (DAY_HI[day] + DAY_LO[day]) / 2, half = (DAY_HI[day] - DAY_LO[day]) / 2; return Math.round((mid + half * Math.sin((d.getHours() - 9) / 24 * 2 * Math.PI)) * 10) / 10; }),
      weather_code: hourTimes.map((d, i) => { const day = Math.floor(i / 24), h = d.getHours(); return day === 0 ? (h < 13 ? 2 : h < 17 ? 3 : h < 20 ? 61 : 1) : DAY_CODES[day]; }),
      precipitation_probability: hourTimes.map((d, i) => { const day = Math.floor(i / 24), h = d.getHours(); return day === 0 ? (h < 13 ? 5 : h < 17 ? 25 : h < 20 ? 60 : 15) : DAY_RAIN[day]; }),
      is_day: hourTimes.map(d => (d.getHours() >= 6 && d.getHours() < 20 ? 1 : 0)),
    },
    daily: {
      time: Array.from({ length: 7 }, (_, i) => ymd(at(0, 0, i))),
      weather_code: DAY_CODES, temperature_2m_max: DAY_HI, temperature_2m_min: DAY_LO, precipitation_probability_max: DAY_RAIN,
    },
  },
};

// ---------- Sensor Box (edge-dashboard/sensors.js: read(); edge-dashboard/fps.js: read(); edge-helper/system.js: stats()) ----------
const SENSORS = [
  { id: '/gpu-sample/0/temperature/0', name: 'GPU Core', hardware: 'Sample GPU', type: 'temperature', value: 61, unit: '°C' },
  { id: '/gpu-sample/0/load/0', name: 'GPU Core', hardware: 'Sample GPU', type: 'load', value: 78, unit: '%' },
  { id: '/gpu-sample/0/load/3', name: 'GPU Memory', hardware: 'Sample GPU', type: 'load', value: 44, unit: '%' },
  { id: '/samplecpu/0/load/0', name: 'CPU Total', hardware: 'Sample CPU', type: 'load', value: 23, unit: '%' },
  { id: '/samplecpu/0/temperature/2', name: 'CPU Package', hardware: 'Sample CPU', type: 'temperature', value: 54, unit: '°C' },
];
const sensors = {
  ok: true, sensors: SENSORS,
  auto: { 'auto:temperature:gpu-temp': SENSORS[0].id, 'auto:load:gpu-load': SENSORS[1].id, 'auto:load:frame-buffer-load': SENSORS[2].id, 'auto:load:package': SENSORS[3].id, 'auto:temperature:cpu-temp': SENSORS[4].id },
  labels: { 'auto:temperature:gpu-temp': 'GPU temperature', 'auto:load:gpu-load': 'GPU usage', 'auto:load:frame-buffer-load': 'GPU memory', 'auto:load:package': 'CPU usage', 'auto:temperature:cpu-temp': 'CPU temperature' },
};
const fps = { available: true, fps: 142, app: 'game' };
const system = { memory: { usedPct: 46.3, usedGB: 14.8, totalGB: 32 }, ts: NOW };

// ---------- Garmin (rows of the fitness-sync `garmin_daily` table, with the columns garmin-edge/widget/index.html selects; newest first) ----------
const G = [   // steps, body battery, high, low, at wake, sleep seconds, sleep score, hrv, resting hr, readiness, stress, load, moderate, vigorous
  [6480, 71, 92, 38, 92, 27300, 84, 68, 47, 79, 24, 412, 22, 14], [11240, 44, 88, 21, 88, 25800, 78, 64, 48, 71, 31, 398, 35, 28],
  [9310, 52, 81, 19, 81, 24300, 71, 59, 50, 62, 36, 371, 18, 41], [12870, 39, 85, 14, 85, 26400, 80, 66, 48, 74, 29, 356, 44, 20],
  [7650, 58, 90, 27, 90, 27900, 86, 70, 46, 82, 22, 340, 12, 0], [10420, 47, 79, 18, 79, 23700, 69, 57, 51, 58, 38, 352, 30, 36],
  [8890, 55, 86, 24, 86, 26100, 79, 63, 49, 70, 30, 330, 26, 12], [9980, 49, 83, 20, 83, 25200, 75, 61, 49, 66, 33, 318, 20, 24],
];
const garmin = G.map(([steps, bb, hi, lo, wake, sleep, score, hrv, rhr, ready, stress, load, mod, vig], i) => ({
  date: ymd(at(0, 0, -i)), updated_at: i ? at(23, 50, -i).toISOString() : new Date(NOW - 12 * MIN).toISOString(), steps,
  body_battery: bb, body_battery_high: hi, body_battery_low: lo, body_battery_at_wake: wake, sleep_seconds: sleep, sleep_score: score, hrv, resting_hr: rhr,
  training_readiness: ready, training_status: 'PRODUCTIVE_1', stress_avg: stress, acute_training_load: load, intensity_minutes_moderate: mod, intensity_minutes_vigorous: vig,
}));

// ---------- Deck (edge-dashboard/server.js GET /api/deck: { config, profile, fg, volume, lights }; lights.js stateNow, obs.js state, battery.js state) ----------
// make.js adds the WoW profile from edge-dashboard/deck.example.json as the second profile. The images are the ones in deck-edge/icons.
const deck = {
  config: {
    grid: { cols: 5, rows: 4 },
    profiles: [{
      id: 'default', name: 'Default', apps: [], grid: { cols: 5, rows: 4 },
      pages: [
        { id: 'main', name: 'Main', buttons: {
          '0,0': { title: 'Terminal', icon: 'edge/terminal-green.svg', action: { type: 'open', command: 'wt.exe' } },
          '1,0': { title: 'Servers', icon: 'edge/folder-ssh.svg', action: { type: 'folder', page: 'servers' } },
          '2,0': { title: 'Record', icon: 'edge/obs-record.svg', action: { type: 'obs', op: 'record' } },
          '0,1': { title: 'Key Light', icon: 'edge/keylight-on.svg', iconOff: 'edge/keylight-off.svg', action: { type: 'keylight', op: 'toggle', light: 'all' } },
          '1,1': { title: 'Office', icon: 'edge/bulb-on.svg', iconOff: 'edge/bulb-off.svg', action: { type: 'hue-room', room: 'room1' } },
          '2,1': { title: 'Relax', icon: 'edge/scene-relax.svg', action: { type: 'hue-scene', scene: 'scene1' } },
          '0,2': { title: 'Mouse', action: { type: 'battery', device: 'sample' } },
          '1,2': { title: 'Bedroom', icon: 'edge/bulb-on.svg', iconOff: 'edge/bulb-off.svg', action: { type: 'hue-room', room: 'room2' } },
          '2,2': { title: 'Save replay', icon: 'edge/shadowplay-save-replay.svg', action: { type: 'shadowplay', op: 'save-replay' } },
          '0,3': { title: '', action: { type: 'text', text: '👍', enter: false } },
          '1,3': { title: 'Screens off', icon: 'edge/screens-off.svg', action: { type: 'screens-off' } },
          '2,3': { title: 'Desk', icon: 'edge/obs-scene.svg', action: { type: 'obs', op: 'scene', scene: 'Desk' } },
          '3,0': { title: 'Office', span: 4, action: { type: 'hue-dim', room: 'room1' } },
          '4,0': { title: '', span: 4, action: { type: 'volume' } },
        } },
        { id: 'servers', name: 'Servers', folder: true, buttons: {
          '0,0': { title: '', action: { type: 'back' } },
          '1,0': { title: 'tower', icon: 'edge/terminal-blue.svg', action: { type: 'open', command: 'ssh tower' } },
          '2,0': { title: 'nas', icon: 'edge/terminal-orange.svg', action: { type: 'open', command: 'ssh nas' } },
        } },
      ],
    }],
  },
  profile: 'default', fg: '',
  volume: { system: { level: 55, muted: false }, apps: {}, fg: '' },
  lights: {
    'keylight:SAMPLE1': { on: true, brightness: 40, kelvin: 4500 },
    'hue-room:room1': { on: true, brightness: 70, name: 'Office' },
    'hue-room:room2': { on: false, brightness: 0, name: 'Bedroom' },
    'hue-scene:scene1': { on: true, name: 'Relax' },
    obs: { connected: true, error: null, record: true, recordPaused: false, stream: false, replay: false, virtualcam: false, scene: 'Desk', scenes: ['Desk', 'Full screen'], muted: {}, inputs: [] },
    'battery:sample': { level: 78, charging: false, name: 'Mouse' },
  },
};

// ---------- Timer (timer-edge/widget/index.html keeps { total, end, left, preset } in localStorage under "timer") ----------
const timer = { total: 15 * MIN, end: NOW + 11 * MIN + 32e3, left: 0, preset: 15 };

module.exports = { NOW, discord, music, notifications, teams, launcher, claude, homelab, weather, sensors, fps, system, garmin, deck, timer };
