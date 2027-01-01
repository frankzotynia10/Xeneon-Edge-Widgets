'use strict';
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs'), os = require('os'), path = require('path');
const { syncFiles, bringYours, YOURS } = require('../sync');
const dir = files => { const d = fs.mkdtempSync(path.join(os.tmpdir(), 'edge-')); put(d, files); return d; };
const put = (d, files) => { for (const [f, t] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(d, f)), { recursive: true }); fs.writeFileSync(path.join(d, f), t); } };
const read = (d, f) => { try { return fs.readFileSync(path.join(d, f), 'utf8'); } catch { return null; } };

test('an update replaces shipped files, drops retired ones and keeps yours', () => {
  const to = dir({});
  const v1 = syncFiles(dir({ 'a/main.js': '1', 'a/old.js': 'x', 'a/_node_modules/ws/index.js': 'ws' }), to);
  assert.equal(read(to, 'a/node_modules/ws/index.js'), 'ws');
  put(to, { 'a/layout.json': 'mine' });
  syncFiles(dir({ 'a/main.js': '2' }), to, [...v1, '../outside']);
  assert.deepEqual([read(to, 'a/main.js'), read(to, 'a/old.js'), read(to, 'a/layout.json')], ['2', null, 'mine']);
});

test('your files come along once and are never overwritten', () => {
  const old = dir({ 'edge-dashboard/layout.json': 'old', 'edge-dashboard/deck-icons/a.png': 'p', 'edge-dashboard/main.js': 'code', 'homelab-edge/helper/config.json': 'c' });
  const to = dir({ 'homelab-edge/helper/config.json': 'newer' });
  assert.deepEqual(bringYours(old, to), ['edge-dashboard/layout.json', 'edge-dashboard/deck-icons']);
  assert.deepEqual([read(to, 'edge-dashboard/layout.json'), read(to, 'edge-dashboard/deck-icons/a.png'), read(to, 'edge-dashboard/main.js'), read(to, 'homelab-edge/helper/config.json')], ['old', 'p', null, 'newer']);
});

test('the App launcher\'s own config.json, with the choice of the script, comes along', () => {
  const old = dir({ 'launcher-edge/helper/config.json': '{ "native": false }', 'launcher-edge/helper/helper.log': 'x' }), to = dir({});
  assert.deepEqual(bringYours(old, to), ['launcher-edge/helper/config.json']);
  assert.equal(read(to, 'launcher-edge/helper/config.json'), '{ "native": false }');
});

test('every git-ignored settings file is brought along', () => {
  const root = path.join(__dirname, '..', '..');
  const rules = fs.readFileSync(path.join(root, '.gitignore'), 'utf8').split(/\r?\n/).map(l => l.trim().replace(/\/$/, ''))
    .filter(l => l && !l.startsWith('#') && !/^(node_modules|\*\.|archive|reference|\.claude|BACKLOG|installer|edge-native)/.test(l));
  for (const r of rules) assert.ok(YOURS.some(y => r.startsWith('**/helper/') ? y.endsWith(r.slice(2)) : y === r), r);
});

test('a copy that was cut short is done again', () => {
  const old = dir({ 'edge-dashboard/layout.json': 'whole' }), to = dir({ 'edge-dashboard/layout.json.copying': 'who' });
  bringYours(old, to);
  assert.equal(read(to, 'edge-dashboard/layout.json'), 'whole');
  assert.equal(read(to, 'edge-dashboard/layout.json.copying'), null);
});
