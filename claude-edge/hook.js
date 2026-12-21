// Claude Code hook: passes the event to the Edge helper (claude-edge/helper, port 6795).
// Set up in ~/.claude/settings.json for SessionStart, UserPromptSubmit, Notification, Stop and SessionEnd.
// It never blocks or fails Claude: no output, always exits 0, and gives up after a second.
'use strict';
const http = require('http');
const os = require('os');

const decode = t => t.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, '&');
const squash = t => t.replace(/\s+/g, ' ').trim();
const tag = (p, name) => { const m = p.match(new RegExp(`<${name}\\b[^>]*>([\\s\\S]*?)</${name}>`)); return m ? squash(decode(m[1])) : ''; };

// What the person actually said, out of the wrappers Claude Code 2.0 puts around a prompt:
//   @"C:\...\uploads\x.png" <wake ...><project><message trigger="true">text<attachment/></message></project></wake>
//   <task-notification>...<summary>Background command "x" completed</summary></task-notification>  (not from you)
// Returns { text, auto }: auto means Claude Code sent it itself, so it doesn't name the session.
function plainPrompt(p) {
  // Uploaded files come first as @"path" references; count them instead of showing the paths.
  // (Only when a wrapper or nothing follows: "@src/app.js why?" typed in the terminal stays as it is.)
  let files = 0;
  const rest = p.replace(/^(\s*@(?:"[^"]*"|\S+))+/, m => { files += (m.match(/@/g) || []).length; return ''; }).trim();
  if (!rest || rest.startsWith('<')) p = rest; else files = 0;
  const attach = n => n ? `📎 ${n} attachment${n > 1 ? 's' : ''}` : '';
  if (/^<wake[\s>]/.test(p)) {
    const msgs = [...p.matchAll(/<message\b([^>]*)>([\s\S]*?)<\/message>/g)];
    const m = msgs.find(x => /\btrigger="true"/.test(x[1])) || msgs[msgs.length - 1];
    if (!m) return { text: attach(files) };
    const n = Math.max(files, (m[2].match(/<attachment\b/g) || []).length);
    const text = squash(decode(m[2].replace(/<attachment\b[\s\S]*?<\/attachment>/g, '').replace(/<[^>]+>/g, '')));
    return { text: text || attach(n) };
  }
  if (/^<task-notification[\s>]/.test(p)) return { text: tag(p, 'summary') || 'Background task finished', auto: true };
  if (/^<command-name[\s>]/.test(p)) return { text: squash(`${tag(p, 'command-name')} ${tag(p, 'command-args')}`) };
  // Any other system wrapper: its text without the tags.
  if (/^<[a-z][\w-]*[\s>]/i.test(p)) return { text: squash(decode(p.replace(/<[^>]+>/g, ' '))), auto: true };
  return { text: squash(p) || attach(files) };
}

let input = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', c => { input += c; });
process.stdin.on('end', () => {
  let e; try { e = JSON.parse(input.replace(/^﻿/, '')); } catch { return; }
  // Only what the widget shows. The prompt is cut short; tool details and the transcript stay out.
  const pr = typeof e.prompt === 'string' ? plainPrompt(e.prompt) : null;
  const body = JSON.stringify({
    session_id: e.session_id, hook_event_name: e.hook_event_name, cwd: e.cwd, transcript_path: e.transcript_path,
    prompt: pr ? pr.text.slice(0, 200) : undefined, prompt_auto: pr && pr.auto || undefined,
    message: e.message, notification_type: e.notification_type,
    user: (() => { try { return os.userInfo().username; } catch { return undefined; } })(),
  });
  const req = http.request({ host: '127.0.0.1', port: 6795, path: '/event', method: 'POST', timeout: 1000,
    headers: { 'content-type': 'application/json', 'x-claude-edge': '1', 'content-length': Buffer.byteLength(body) } });
  req.on('error', () => {});
  req.on('timeout', () => req.destroy());
  req.end(body);
});
setTimeout(() => process.exit(0), 1500).unref();
