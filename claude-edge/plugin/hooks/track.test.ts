import { expect, test } from 'claude-code/testing'
import { doing, nextSteps, titleIn } from './track'

test('tasks: create, start, finish, delete, and a new list after a finished one', async () => {
  let s = nextSteps([], 'TaskCreate', { subject: 'One' }, { task: { id: '7' } })
  s = nextSteps(s, 'TaskCreate', { subject: 'Two' }, { task: { id: '8' } })
  s = nextSteps(s, 'TaskUpdate', { taskId: '7', status: 'completed' }, {})
  s = nextSteps(s, 'TaskUpdate', { taskId: '8', status: 'in_progress' }, {})
  expect(s.map(x => x.status).join()).toBe('completed,in_progress')
  s = nextSteps(s, 'TaskUpdate', { taskId: '8', status: 'deleted' }, {})
  expect(s.length).toBe(1)
  s = nextSteps(s, 'TaskCreate', { subject: 'Next' }, { task: { id: '9' } })
  expect(s.map(x => x.text).join()).toBe('Next')
})

test('other tools leave the list as it is', async () => {
  const s = nextSteps([], 'TodoWrite', { todos: [{ content: 'A', status: 'in_progress' }] }, {})
  expect(s[0]?.text).toBe('A')
  expect(nextSteps(s, 'Bash', { command: 'ls' }, {})).toBe(s)
})

test('a command never shows its arguments', async () => {
  expect(doing('Bash', { command: 'TOKEN=abc curl -H secret' })).toBe('Bash · curl')
  expect(doing('Bash', { command: 'PGPASSWORD="my secret" A=1 psql -c x' })).toBe('Bash · psql')
  expect(doing('Bash', { command: 'P="a\\"b secret" psql' })).toBe('Bash')
  expect(doing('mcp__mail__send', { description: 'private' })).toBe('send')
  expect(doing('Read', { file_path: 'C:\\dev\\app\\main.js' })).toBe('Read · main.js')
})

test('the title: yours before the written one, the newest of each', async () => {
  const ai = '{"type":"ai-title","aiTitle":"Old"}\n{"type":"ai-title","aiTitle":"Fix \\"it\\""}\n'
  expect(titleIn(ai)).toBe('Fix "it"')
  expect(titleIn(`{"customTitle":"Mine"}\n${ai}`)).toBe('Mine')
  expect(titleIn('nothing')).toBe('')
})
