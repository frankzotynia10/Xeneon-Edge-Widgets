// Reading a JSON file that people also edit by hand, such as prefs.json. Notepad's "UTF-8 with BOM" and Windows
// PowerShell's Set-Content -Encoding UTF8 put a byte order mark in front, which JSON.parse refuses: without taking
// it off, a file saved that way counts as empty, and the next choice the dashboard saves replaces all of it.
'use strict';
const fs = require('fs');

// What is in the file. Throws when it can't be read or is not JSON.
const parseJsonFile = file => JSON.parse(fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, ''));
// The same, or `fallback` when it can't be read or is not JSON.
const readJson = (file, fallback) => { try { return parseJsonFile(file); } catch { return fallback; } };

module.exports = { parseJsonFile, readJson };
