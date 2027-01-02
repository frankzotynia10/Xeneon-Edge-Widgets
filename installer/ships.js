// Which of the repo's files the installer ships. edge-native ships as the built exe only, not as source (stage.js).
'use strict';
const SKIP = /^(installer|docs|\.github|\.claude|\.claude-plugin|edge-native|wow-streamdeck(?!\/png\/)|claude-edge\/(test|plugin)|discord-edge\/helper\/test|edge-helper\/test|edge-dashboard\/test|launcher-edge\/test|apple-music-edge\/test|teams-edge\/test)\/|\.icuewidget$|^\.gitignore$/;
module.exports = { ships: file => !SKIP.test(file) };
