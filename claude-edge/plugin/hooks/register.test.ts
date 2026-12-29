import { expect, mock, test } from 'claude-code/testing'

test('tool results pass through, and steps stay with their session', async ($, on) => {
  let id = 'first'
  const clock = mock.clock(on)
  const sent: string[] = []
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: id }))
  on('session.usage', () => ({ value: { startedAt: 0, context: { window: 200_000, percent: 12 }, rateLimits: [] } }))
  on('agent.list', () => ({ value: [] }))
  on('env.get', () => ({ value: 'me' }))
  on('http.fetch', (_, e) => { sent.push(String(e.init?.body)); return { value: { status: 204, ok: true, headers: {}, text: '' } } })
  on('tool.call', () => ({ result: { task: { id: '1', subject: 'One' } } }))
  const flush = () => clock.advance(500)

  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  const ran = await $.tool.call({ tool: 'TaskCreate', subject: 'One', description: 'd' })
  expect(JSON.stringify(ran.result)).toBe('{"task":{"id":"1","subject":"One"}}')
  await flush()
  expect(JSON.parse(sent.at(-1)!).steps.total).toBe(1)

  id = 'second'
  await $.tool.call({ tool: 'Bash', command: 'ls', agentId: 'a' } as never)
  await flush()
  const last = JSON.parse(sent.at(-1)!)
  expect(last.session_id).toBe('second')
  expect(last.steps.total).toBe(0)
})
