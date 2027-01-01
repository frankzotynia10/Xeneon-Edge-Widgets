// Collects what the installer ships into stage/: the repo's files, the helpers' one dependency (ws),
// node.exe and edge-native.exe, so the PC needs neither git, Node nor Rust.
// Run `npm ci` in discord-edge/helper and `cargo build --release` in edge-native/ first.
'use strict';
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const OUT = path.join(__dirname, 'stage');
const SKIP = /^(installer|docs|\.github|\.claude|\.claude-plugin|edge-native|wow-streamdeck(?!\/png\/)|claude-edge\/(test|plugin)|discord-edge\/helper\/test|edge-helper\/test|edge-dashboard\/test|launcher-edge\/test)\/|\.icuewidget$|^\.gitignore$/;
// edge-native ships as the built exe only, not as source.
const NATIVE = path.join(ROOT, 'edge-native', 'target', 'release', 'edge-native.exe');
if (!fs.existsSync(NATIVE)) throw new Error(`${NATIVE} is missing. Run \`cargo build --release\` in edge-native/ first.`);

fs.rmSync(OUT, { recursive: true, force: true });
const files = execFileSync('git', ['ls-files', '-z'], { cwd: ROOT, encoding: 'utf8' }).split('\0').filter(f => f && !SKIP.test(f));
for (const f of files) {
  fs.mkdirSync(path.dirname(path.join(OUT, f)), { recursive: true });
  fs.copyFileSync(path.join(ROOT, f), path.join(OUT, f));
}
// The packager may drop folders called node_modules, so they travel as _node_modules (sync.js puts the name back).
for (const w of ['discord', 'apple-music', 'notifications', 'teams'])
  fs.cpSync(path.join(ROOT, 'discord-edge', 'helper', 'node_modules', 'ws'), path.join(OUT, `${w}-edge`, 'helper', '_node_modules', 'ws'), { recursive: true });
if (process.platform === 'win32') { fs.mkdirSync(path.join(OUT, 'node')); fs.copyFileSync(process.execPath, path.join(OUT, 'node', 'node.exe')); }
fs.mkdirSync(path.join(OUT, 'edge-native'));
fs.copyFileSync(NATIVE, path.join(OUT, 'edge-native', 'edge-native.exe'));
console.log(`Staged ${files.length} files`);
