// "native": false in prefs.json keeps edge-native.exe out of it: the Deck's key sender is then deck-keys.ps1 and the
// mouse lock mouse-lock.ps1, as they were before there was an exe. Each of them reads it once, when the dashboard
// starts. The dashboard keeps its own choices in that file and leaves what it doesn't know alone, so a line added by
// hand stays.
'use strict';
const fs = require('fs');
const { parseJsonFile } = require('./json-file');

// What the file says, or undefined when there is none or it says nothing about it. `who` is who asks, for the line in
// the log about a file that can't be read.
function nativePref(file, who, log) {
  if (!fs.existsSync(file)) return undefined;
  try { return parseJsonFile(file).native; }
  catch (e) { log(`${who}: prefs.json can't be read, so "native" in it counts for nothing: ${e.message}`); return undefined; }
}

module.exports = { nativePref };
