'use strict';
// Everything here runs on fakes: no process is started and no file is looked at.
const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const { findNative } = require('../native');

const ROOT = path.resolve('app');   // never read or written: the exists check is a fake too
const DIR = path.join(ROOT, 'apple-music-edge', 'helper');
const INSTALLED = path.join(ROOT, 'edge-native', 'edge-native.exe');
const BUILT = path.join(ROOT, 'edge-native', 'target', 'release', 'edge-native.exe');

test('findNative: the installed exe goes before a built one, and without either there is none', () => {
  assert.equal(findNative(DIR, p => [BUILT, INSTALLED].includes(p)), INSTALLED);
  assert.equal(findNative(DIR, p => p === BUILT), BUILT);
  assert.equal(findNative(DIR, () => false), null);
  // Every helper's folder is two levels below the root, so they all find the same exe.
  assert.equal(findNative(path.join(ROOT, 'discord-edge', 'helper'), p => p === INSTALLED), INSTALLED);
});
