import assert from 'node:assert/strict'
import test from 'node:test'
import { merge, speak, Touched, type Change, type Live } from '../src/changes.ts'
import type { State } from '../src/api.ts'

const row = (id: string, chat: string, more = {}) => ({ id, conversation_id: chat, status: 'running', input_open: true,
  progress: '', live_message: '', created_at: '2026-01-0' + id.slice(-1), ...more })
const chat = (id: string, more = {}) => ({ id, status: 'complete', updated_at: '2026-01-0' + id.slice(-1), ...more })
const state = (more = {}) => ({ user: 'example', project_id: 'p', conversation_id: 'c1',
  projects: [{ id: 'p', name: 'P' }, { id: 'q', name: 'Q' }],
  conversations: [chat('c2'), chat('c1', { status: 'running', running_id: 'r1', preview: '' })],
  runs: [row('r1', 'c1')], sprints: [], mini_sprints: [row('r2', 'c2', { status: 'complete' })], ...more }) as unknown as State

function asked(changes: Change[], data = state(), chat = 'c1') {
  const touched = new Touched(changes, data)
  const params = new URLSearchParams()
  touched.ask(params, chat)
  return { all: touched.everything, ...Object.fromEntries(params), here: [...touched.here].sort().join(), anywhere: [...touched.anywhere].sort().join() }
}

test('what an event leaves out is read in full', () => {
  for (const change of [{}, { project: 'p' }]) {
    assert.equal(asked([{ about: 'records', project: 'p' }, change]).all, true)
  }
})

test('only the touched chats are read', () => {
  assert.deepEqual(asked([{ project: 'p', about: 'work', chats: ['c2'] }]),
    { all: false, about: 'work', projects: 'p', chats: 'c2', here: 'any,work', anywhere: 'any,work' })
  assert.equal(asked([{ project: 'p', about: 'work', chats: ['c1'] }]).here, 'any,chat,work')
  // One that names no chat may be about any of them.
  const both = asked([{ project: 'p', about: 'work', chats: ['c2'] }, { project: 'p', about: 'github' }])
  assert.equal('chats' in both, false)
  assert.equal(both.here, 'any,chat,github,work')
  // Without an open chat the server picks one from the whole list.
  assert.equal('chats' in asked([{ project: 'p', about: 'work', chats: ['c2'] }], state(), ''), false)
  // Work of a teammate.
  assert.equal(asked([{ project: 'p', about: 'work', chats: [] }]).chats, '')
})

test('another project shows as its row', () => {
  assert.deepEqual(asked([{ project: 'q', about: 'work', chats: ['c9'] }]),
    { all: false, about: 'attention', projects: 'q', chats: '', here: '', anywhere: 'any,work' })
  assert.equal(asked([{ project: 'q' }]).anywhere, 'all')
})

test('the queue of another project moves the turns that wait here', () => {
  assert.equal(asked([{ about: 'queue', chats: [] }]).about, 'attention')
  // The server woke turns somewhere, maybe here.
  assert.equal(asked([{ about: 'queue' }]).about, 'queue')
  const waiting = state({ conversations: [chat('c1', { status: 'queued' })] })
  for (const change of [{ about: 'queue' as const, chats: [] }, { project: 'q', about: 'queue' as const, chats: [] }]) {
    const read = asked([change], waiting)
    assert.equal(read.about, 'queue')
    assert.equal('chats' in read, false)
  }
})

test('a part goes over what is there', () => {
  const data = state()
  const params = new URLSearchParams({ conversation: 'c1', about: 'work', projects: 'p', chats: 'c2' })
  const part = { user: 'example', project_id: 'p', conversation_id: 'c1', projects: [{ id: 'p', name: 'New' }],
    conversations: [chat('c2', { title: 'New' })], sprints: [], mini_sprints: [row('r3', 'c2')] } as unknown as Partial<State>
  const next = merge(data, part, params)!
  assert.deepEqual(next.projects.map(p => p.name), ['New', 'Q'])
  assert.deepEqual(next.conversations.map(t => t.title), ['New', undefined])
  assert.deepEqual(next.mini_sprints.map(r => r.id), ['r3'])
  assert.equal(next.runs, data.runs)
  // A chat that is gone.
  assert.deepEqual(merge(data, { ...part, conversations: [] }, params)!.conversations.map(t => t.id), ['c1'])
  // Another person, project or chat, or a project that came or went: read everything.
  for (const other of [{ user: 'x' }, { project_id: 'q' }, { conversation_id: 'c2' }, { projects: [] }, { projects: [{ id: 'p' }, { id: 'z' }] }]) {
    assert.equal(merge(data, { ...part, ...other } as Partial<State>, params), null)
  }
})

test('live text shows wherever its turn stands', () => {
  const live: Live = { project: 'p', id: 'r1', conversation_id: 'c1', input_open: true, active_unit: null, progress: 'Reading', live_message: 'Hello' }
  const data = state()
  const next = speak(data, live) as State
  assert.equal(next.runs[0].live_message, 'Hello')
  assert.equal(next.conversations[1].preview, 'Hello')
  assert.equal(next.mini_sprints, data.mini_sprints)
  assert.equal((speak(data, { ...live, live_message: '' }) as State).conversations[1].preview, 'Reading')
  // A turn that is not here, or is over, changes nothing.
  assert.equal(speak(data, { ...live, id: 'r9' }), data)
  assert.equal(speak(state({ runs: [row('r1', 'c1', { status: 'complete' })], conversations: [] }), live) === 'behind', false)
  // It went on to another step since the last read.
  assert.equal(speak(data, { ...live, input_open: false }), 'behind')
  const wake = state({ mini_sprints: [row('r2', 'c2', { status: 'complete', job_followup: { id: 'r1', status: 'running', input_open: true } })] })
  assert.equal((speak(wake, live) as State).mini_sprints[0].job_followup!.live_message, 'Hello')
})
