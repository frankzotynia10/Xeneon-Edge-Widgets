'use strict';
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { execFileSync } = require('child_process');
const { ships } = require('../ships');
const files = execFileSync('git', ['ls-files', '-z'], { cwd: path.resolve(__dirname, '..', '..'), encoding: 'utf8' }).split('\0').filter(Boolean);

test('no test is shipped', () => {
  const tests = files.filter(f => /(^|\/)test\//.test(f));
  assert.ok(tests.includes('launcher-edge/test/bridge.test.js'));
  assert.deepEqual(tests.filter(ships), []);
});

test('all of a helper\'s and the dashboard\'s own code and scripts are shipped', () => {
  const code = files.filter(f => /^([^/]+-edge\/helper|edge-helper|edge-dashboard)\/[^/]+\.(js|ps1|cs|html|vbs|json)$/.test(f));
  for (const f of ['launcher-edge/helper/bridge.js', 'launcher-edge/helper/launcher.ps1', 'launcher-edge/helper/config.example.json', 'edge-helper/native.js', 'edge-dashboard/main.js']) assert.ok(code.includes(f), f);
  assert.deepEqual(code.filter(f => !ships(f)), []);
});
