// Collects what the installer ships into stage/: the repo's files, the helpers' one dependency (ws) and
// node.exe, so the PC needs neither git nor Node. Run `npm ci` in discord-edge/helper first.
'use strict';
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const OUT = path.join(__dirname, 'stage');
const SKIP = /^(installer|\.github|\.claude|\.claude-plugin|wow-streamdeck(?!\/png\/)|claude-edge\/(test|plugin))\/|\.icuewidget$|^\.gitignore$/;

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
console.log(`Staged ${files.length} files`);
