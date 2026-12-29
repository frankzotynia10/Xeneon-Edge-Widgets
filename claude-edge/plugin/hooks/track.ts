// The plugin's plain logic, without the engine: the step list, and what an agent is doing.
export type Step = { id: string; text: string; status: 'pending' | 'in_progress' | 'completed' }
type Fields = Record<string, unknown>

const short = (s: unknown, n: number): string => {
  const t = typeof s === 'string' ? s.replace(/\s+/g, ' ').trim() : ''
  return t.length > n ? `${t.slice(0, n - 1)}…` : t
}
const statusOf = (s: unknown): Step['status'] => (s === 'completed' || s === 'in_progress' ? s : 'pending')
const listOf = (items: unknown[]): Step[] =>
  items.slice(0, 100).map((x, i) => {
    const { content, status } = (x ?? {}) as Fields
    return { id: String(i + 1), text: short(content, 90), status: statusOf(status) }
  })

/** The session's name out of the end of its transcript: a title you gave it, else the one Claude Code wrote. */
export function titleIn(tail: string): string {
  const last = (re: RegExp): string | undefined => [...tail.matchAll(re)].at(-1)?.[1]
  const found = last(/"customTitle":("(?:[^"\\]|\\.)*")/g) ?? last(/"aiTitle":("(?:[^"\\]|\\.)*")/g)
  try { return found ? short(JSON.parse(found), 80) : '' } catch { return '' }
}

/** The step list after a tool call that went through; the same array when the call wasn't about steps. */
export function nextSteps(steps: Step[], tool: string, input: Fields, result: unknown): Step[] {
  if (tool === 'TodoWrite' && Array.isArray(input.todos)) return listOf(input.todos)

  if (tool === 'TaskCreate') {
    const id = (result as { task?: { id?: unknown } } | undefined)?.task?.id
    if (id === undefined) return steps
    // A finished list makes way for the next one.
    const kept = steps.every(s => s.status === 'completed') ? [] : steps
    return [...kept, { id: String(id), text: short(input.subject, 90), status: 'pending' }]
  }
  if (tool === 'TaskUpdate') {
    const id = String(input.taskId)
    if (!steps.some(s => s.id === id)) return steps
    if (input.status === 'deleted') return steps.filter(s => s.id !== id)
    return steps.map(s => s.id !== id ? s : {
      ...s,
      ...(input.status !== undefined && { status: statusOf(input.status) }),
      ...(typeof input.subject === 'string' && { text: short(input.subject, 90) }),
    })
  }

  // The desktop app's own step list.
  if (tool === 'mcp__ccd_turn__wrap_up') return steps.map(s => ({ ...s, status: 'completed' }))
  if (tool === 'mcp__ccd_turn__update_plan') {
    if (Array.isArray(input.items)) return listOf(input.items)
    const list = steps.map(s => ({ ...s }))
    if (input.advance === true) {
      const now = list.find(s => s.status === 'in_progress')
      const after = list.find(s => s.status === 'pending')
      if (now) now.status = 'completed'
      if (after) after.status = 'in_progress'
    }
    if (Array.isArray(input.done)) for (const n of input.done) { const s = list[Number(n) - 1]; if (s) s.status = 'completed' }
    if (typeof input.start === 'number') { const s = list[input.start - 1]; if (s) s.status = 'in_progress' }
    return list
  }
  return steps
}

// The program a command runs, past any NAME=value in front; nothing when quoting makes that unclear.
const program = (command: string): string => {
  const word = command.trim().replace(/^(?:\w+=(?:"[^"]*"|'[^']*'|[^\s"']*)\s+)+/, '').split(/\s+/)[0] ?? ''
  return /^[\w./\\:-]+$/.test(word) ? word : ''
}

/** One line on what a tool call does. A command shows its description or program only: its arguments can hold secrets. */
export function doing(tool: string, input: Fields): string {
  // Another server's tool: its fields can hold anything (a mail, a query), so only its name.
  if (tool.startsWith('mcp__')) return short(tool.split('__').pop(), 70)
  const file = input.file_path ?? input.notebook_path
  const what =
    typeof file === 'string' ? file.split(/[\\/]/).pop()
    : typeof input.description === 'string' ? input.description
    : typeof input.command === 'string' ? program(input.command)
    : input.pattern ?? input.query
  return [tool, short(what, 70)].filter(Boolean).join(' · ')
}
