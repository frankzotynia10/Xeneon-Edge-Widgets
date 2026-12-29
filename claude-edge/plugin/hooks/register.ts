// Claude Code plugin: sends what the settings hooks can't see (usage limits, context, steps, running
// agents) to the Edge helper on localhost:6795. claude-edge/hook.js still reports the session's state.
// It only listens: prompts, tool calls and results pass through untouched, and errors are swallowed.
import type { EngineInterface, Register } from 'claude-code'
import { doing, nextSteps } from './track'
import type { Step } from './track'

const URL = 'http://127.0.0.1:6795/live'
const CHECK = 5_000        // look for changes this often
const HEARTBEAT = 30_000   // and send at least this often: the helper drops what it hasn't heard about in 90 s

let steps: Step[] = []
let stepsOf = ''           // the session the steps belong to: /clear and /resume change it within one process
const activity = new Map<string, string>()   // agent id -> what it's doing
let limitsAt = 0           // when the limits were last read from Claude, so an idle session's old ones never win
let last = '', lastAt = 0
let isQueued = false

async function sameSession($: EngineInterface): Promise<void> {
  const id = await $.session.id()
  if (id !== stepsOf) { steps = []; stepsOf = id }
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
      session_id, user, limitsAt,
      limits: limitsAt ? usage.rateLimits : [],
      context: usage.context.percent,
      steps: { done: steps.filter(s => s.status === 'completed').length, total: steps.length, now: steps.find(s => s.status === 'in_progress')?.text },
      agents: running.map(a => ({ id: a.id, name: a.description || a.type, doing: activity.get(a.id), since: a.startTime })),
    })
    if (body === last && at - lastAt < HEARTBEAT) return
    const { ok } = await $.http.fetch(URL, { method: 'POST', body, timeoutMs: 1_000, headers: { 'content-type': 'application/json', 'x-claude-edge': '1' } })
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
