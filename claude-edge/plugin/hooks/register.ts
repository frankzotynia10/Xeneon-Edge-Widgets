// Claude Code plugin: sends what the settings hooks can't see (usage limits, context, steps, running
// agents) to the Edge helper on localhost:6795. claude-edge/hook.js still reports the session's state.
// On another machine, reached through an SSH tunnel, there is no hook.js: there the plugin reports the
// state, title and prompt as well, with the machine's name. Linux and Mac always count as another machine;
// a Windows one has to say so with CLAUDE_EDGE_REMOTE=1, because the PC with the Edge runs Windows too.
// It only listens: prompts, tool calls and results pass through untouched, and errors are swallowed.
import type { EngineInterface, Register } from 'claude-code'
import { doing, nextSteps, titleIn } from './track'
import type { Step } from './track'

const URL = 'http://127.0.0.1:6795/live'
const HEADERS = { 'content-type': 'application/json', 'x-claude-edge': '1' }
const CHECK = 5_000        // look for changes this often
const HEARTBEAT = 30_000   // and send at least this often: the helper drops what it hasn't heard about in 90 s

let steps: Step[] = []
let stepsOf = ''           // the session the steps belong to: /clear and /resume change it within one process
const activity = new Map<string, string>()   // agent id -> what it's doing
let limitsAt = 0           // when the limits were last read from Claude, so an idle session's old ones never win
let last = '', lastAt = 0
let host: string | undefined   // this machine's name; '' on the PC with the Edge, where hook.js reports the sessions
let task = '', message = ''    // the first prompt, which names a session without a title, and the latest one
let title = '', titleOf = '', titleAt = -Infinity

// Messages Claude Code sends itself: shown while it works on them, but they don't name the session.
const AUTO = ['task-notification', 'scheduled-trigger', 'auto-continuation', 'peer', 'peer-send-message', 'plugin', 'coordinator', 'observer', 'observer-activity']
const TAIL = 256 * 1024
let isQueued = false

async function sameSession($: EngineInterface): Promise<void> {
  const id = await $.session.id()
  if (id !== stepsOf) { steps = []; stepsOf = id; task = message = title = titleOf = ''; titleAt = -Infinity }
}

async function hostName($: EngineInterface): Promise<string> {
  if (host === undefined) {
    if ((await $.env.get('OS')) === 'Windows_NT' && (await $.env.get('CLAUDE_EDGE_REMOTE')) !== '1') host = ''
    else host = await $.process.run(['hostname'], { timeoutMs: 3_000 }).then(r => r.stdout.trim().split('.')[0], () => '') || 'remote'
  }
  return host
}

// What hook.js and the helper find out on the PC itself.
async function remote($: EngineInterface, at: number) {
  const machine = await hostName($)
  if (!machine) return undefined
  const [info, cwd, turns] = await Promise.all([$.session.info(), $.session.cwd(), $.session.turns()])
  try {
    const { size, mtimeMs } = await $.fs.stat(info.transcriptPath)
    const seen = `${size} ${mtimeMs}`
    if (seen !== titleOf && at - titleAt > 15_000) {
      titleOf = seen; titleAt = at
      const from = Math.max(0, size - TAIL)
      title = titleIn(await $.fs.read(info.transcriptPath, { offset: from, length: size - from })) || title
    }
  } catch { /* no transcript yet */ }
  const status = info.state?.status
  return {
    host: machine, cwd, title, task, message,
    state: status === 'busy' ? 'working' : status === 'waiting' ? 'waiting' : turns > 0 ? 'done' : 'idle',
    waitingFor: info.state?.waitingFor,
  }
}

async function push($: EngineInterface): Promise<void> {
  try {
    await sameSession($)
    const [session_id, usage, agents, user, at] = await Promise.all([
      $.session.id(), $.session.usage(), $.agent.list(), $.env.get('USERNAME'), $.clock.now(),
    ])
    const running = agents.filter(a => a.taskStatus === 'running')
    for (const id of activity.keys()) if (!running.some(a => a.id === id)) activity.delete(id)
    const body = JSON.stringify({
      session_id, user, remote: await remote($, at), limitsAt,
      limits: limitsAt ? usage.rateLimits : [],
      context: usage.context.percent,
      steps: { done: steps.filter(s => s.status === 'completed').length, total: steps.length, now: steps.find(s => s.status === 'in_progress')?.text },
      agents: running.map(a => ({ id: a.id, name: a.description || a.type, doing: activity.get(a.id), since: a.startTime })),
    })
    if (body === last && at - lastAt < HEARTBEAT) return
    const { ok } = await $.http.fetch(URL, { method: 'POST', body, timeoutMs: 1_000, headers: HEADERS })
    if (ok) { last = body; lastAt = at }
  } catch { /* the helper isn't running: the next check tries again */ }
}

// Several events close together make one post.
function queue($: EngineInterface): void {
  if (isQueued) return
  isQueued = true
  $.clock.after(400, () => { isQueued = false; void push($) })
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    const started = await next(e)
    $.clock.every(CHECK, () => void push($))
    queue($)
    return started
  })

  on('session.state', async ($, e, next) => {
    queue($)
    return next(e)
  })

  on('prompt.submit', async ($, e, next) => {
    try {
      if (!e.isMeta && e.text) {
        await sameSession($)
        message = e.text.slice(0, 200)
        if (!task && !AUTO.includes(e.origin.kind)) task = message
        queue($)
      }
    } catch { /* only the widget misses out */ }
    return next(e)
  })

  on('session.end', async ($, e, next) => {
    try {
      const machine = await hostName($)
      if (machine) await $.http.fetch(URL, { method: 'POST', timeoutMs: 500, headers: HEADERS, body: JSON.stringify({ session_id: e.sessionId, remote: { host: machine, ended: true } }) })
    } catch { /* the helper drops it by itself in 90 s */ }
    return next(e)
  })

  on('session.measure', async ($, e, next) => {
    try { if (e.changed.includes('rateLimits')) limitsAt = await $.clock.now(); queue($) } catch { /* only the widget misses out */ }
    return next(e)
  })

  on('tool.call', async ($, e, next) => {
    try {
      if (e.agentId !== undefined) { activity.set(e.agentId, doing(e.tool, e as unknown as Record<string, unknown>)); queue($) }
    } catch { /* only the widget misses out */ }
    const ran = await next(e)
    try {
      if (e.agentId === undefined && ran.deny === undefined && !ran.isError) {
        await sameSession($)
        const after = nextSteps(steps, e.tool, e as unknown as Record<string, unknown>, ran.result)
        if (after !== steps) { steps = after; queue($) }
      }
    } catch { /* only the widget misses out */ }
    return ran
  })

  on('agent.spawn', async ($, e, next) => {
    const started = await next(e)
    queue($)
    return started
  })

  on('turn.complete', async ($, e, next) => {
    const done = await next(e)
    queue($)
    return done
  })
}
