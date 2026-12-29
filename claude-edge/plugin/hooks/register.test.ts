import { expect, mock, test } from 'claude-code/testing'

test('tool results pass through, and steps stay with their session', async ($, on) => {
  let id = 'first'
  const clock = mock.clock(on)
  const sent: string[] = []
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: id }))
  on('session.usage', () => ({ value: { startedAt: 0, context: { window: 200_000, percent: 12 }, rateLimits: [] } }))
  on('agent.list', () => ({ value: [] }))
  on('env.get', (_, e) => ({ value: JSON.stringify(e).includes('OS') ? 'Windows_NT' : 'me' }))
  on('http.fetch', (_, e) => { sent.push(String(e.init?.body)); return { value: { status: 204, ok: true, headers: {}, text: '' } } })
  on('tool.call', () => ({ result: { task: { id: '1', subject: 'One' } } }))
  const flush = () => clock.advance(500)

  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  const ran = await $.tool.call({ tool: 'TaskCreate', subject: 'One', description: 'd' })
  expect(JSON.stringify(ran.result)).toBe('{"task":{"id":"1","subject":"One"}}')
  await flush()
  expect(JSON.parse(sent.at(-1)!).steps.total).toBe(1)
  // On Windows hook.js reports the session.
  expect(JSON.parse(sent.at(-1)!).remote).toBe(undefined)

  id = 'second'
  await $.tool.call({ tool: 'Bash', command: 'ls', agentId: 'a' } as never)
  await flush()
  const last = JSON.parse(sent.at(-1)!)
  expect(last.session_id).toBe('second')
  expect(last.steps.total).toBe(0)
})

test('on another machine the plugin reports the session itself', async ($, on) => {
  const clock = mock.clock(on)
  const sent: any[] = []
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'far' }))
  on('session.usage', () => ({ value: { startedAt: 0, context: { window: 200_000 }, rateLimits: [] } }))
  on('session.info', () => ({ value: { transcriptPath: '/t.jsonl', state: { status: 'waiting', waitingFor: 'permission prompt' } } }))
  on('session.cwd', () => ({ value: '/home/me/repo' }))
  on('session.turns', () => ({ value: 1 }))
  on('agent.list', () => ({ value: [] }))
  on('env.get', () => ({ value: undefined }))
  on('process.run', () => ({ value: { exitCode: 0, stdout: 'box.lan\n', stderr: '' } }) as any)
  on('fs.stat', () => ({ value: { kind: 'file', size: 20, mtimeMs: 1, isLink: false } }))
  on('fs.read', () => ({ value: '{"customTitle":"Mine"}' }) as any)
  on('prompt.submit', (_, e) => ({ text: e.text }) as any)
  on('http.fetch', (_, e) => { sent.push(JSON.parse(String(e.init?.body))); return { value: { status: 204, ok: true, headers: {}, text: '' } } })

  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await $.prompt.submit({ text: 'Task done', wait: false, origin: { kind: 'task-notification' } } as never)
  await $.prompt.submit({ text: 'Do it', wait: false, origin: { kind: 'bridge' } } as never)
  await clock.advance(500)
  expect(JSON.stringify(sent.at(-1).remote)).toBe(JSON.stringify({
    host: 'box', cwd: '/home/me/repo', title: 'Mine', task: 'Do it', message: 'Do it', state: 'waiting', waitingFor: 'permission prompt',
  }))
})
