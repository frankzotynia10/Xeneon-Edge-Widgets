// edge-native.exe, the small native program in ../edge-native: where it is. Shared by the helpers that use the exe.
'use strict';
const path = require('path');

// dir is a helper's own folder (<root>/<widget>-edge/helper).
// The installer puts the exe in <install root>/edge-native; in a checkout it's where cargo builds it.
function findNative(dir, exists) {
  const home = path.join(dir, '..', '..', 'edge-native');
  return [path.join(home, 'edge-native.exe'), path.join(home, 'target', 'release', 'edge-native.exe')].find(p => exists(p)) || null;
}

module.exports = { findNative };
