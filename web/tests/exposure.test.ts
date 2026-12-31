import { test } from 'node:test'
import assert from 'node:assert/strict'
import { chatRoute, exposedRuns, handledHistory, handledLine, headline, hiddenLength, placeDetail, placeName, rotateRoute, ruleLabel, seenCount } from '../src/exposure.ts'
import type { Exposure } from '../src/api.ts'

const base: Exposure = {
  id: 'f1', kind: 'shape', rule: 'GitHub token', count: 1, first_seen: '2026-12-22T10:00:00Z', last_seen: '2026-12-22T10:00:00Z',
  status: 'open', project_id: 'p', project_name: 'Calculator',
  places: [{ at: 1, surface: 'shell', detail: 'cat .env', direction: 'command', chat: 'c', run: 'r1', role: 'DEV', chat_title: 'Fix login' }],
}

test('a token shape is information: kind, chat, how and where', () => {
  assert.equal(headline(base), 'Possible GitHub token seen in chat Fix login (command output, cat .env).')
  assert.equal(headline({ ...base, rule: 'password or token assignment', places: [{ at: 1, surface: 'chat message', direction: 'person', chat: 'c', role: 'OPS' }] }),
    'Possible password seen in DevOps (sent in chat).')
  assert.equal(placeName(undefined), 'the server')
  assert.equal(placeDetail({ at: 1, surface: 'answer', direction: 'model' }), '(written by the agent)')
  assert.equal(ruleLabel('API key'), 'API key')
  assert.equal(rotateRoute(base), undefined)
})

test('a vault key names its entry and Rotate goes to that entry', () => {
  const key: Exposure = { ...base, kind: 'vault', rule: undefined, entry_id: 'e1', entry_name: 'Deploy key', entry_exists: true }
  assert.equal(headline(key), 'Key exposed to an agent. Rotate Deploy key.')
  assert.deepEqual(rotateRoute(key), { global: 'vault', rotate: 'e1' })
  assert.deepEqual(rotateRoute({ ...key, entry_project: 'p' }), { tab: 'Settings', project: 'p', settings: 'tokens', rotate: 'e1' })
  assert.equal(headline({ ...key, status: 'handled', handled_by: 'rotation' }), 'Key exposed to an agent: Deploy key.')
  const gone = { ...key, entry_exists: false }
  assert.equal(headline(gone), 'Key exposed to an agent. Its vault entry is gone.')
  assert.equal(rotateRoute(gone), undefined)
})

test('counts, handled words and the turns that get a mark', () => {
  assert.equal(seenCount(base), '')
  assert.equal(seenCount({ ...base, count: 3 }), 'Seen 3 times')
  assert.equal(handledLine(base), '')
  assert.equal(handledLine({ ...base, status: 'handled', handled_by: 'rotation' }), 'Closed by rotation')
  assert.equal(handledLine({ ...base, status: 'handled', handled_by: 'tester@example.com' }), 'Handled by tester@example.com')
  const runs = exposedRuns([base, { ...base, id: 'f2', status: 'handled', places: [{ ...base.places[0], run: 'r2' }] }])
  assert.deepEqual([...runs], ['r1'])
})

test('Open in chat goes to the turn, only in the reader\'s own chat', () => {
  const own = (place: object, finding: object = {}) =>
    chatRoute({ ...base, ...finding, places: [{ ...base.places[0], own: true, ...place }] })
  assert.deepEqual(own({}), { tab: 'Chats', project: 'p', conversation: 'c', turn: 'r1' })
  assert.deepEqual(own({ role: 'OPS' }, { project_id: undefined }), { ops: 'c', project: undefined })
  assert.equal(chatRoute(base), undefined)
  assert.equal(own({ chat: undefined }), undefined)
  assert.equal(chatRoute({ ...base, places: [] }), undefined)
  assert.equal(hiddenLength(1), '1 character')
  assert.equal(hiddenLength(15), '15 characters')
})

test('history excludes open warnings and sorts by when they were handled', () => {
  const older: Exposure = { ...base, id: 'older', status: 'handled', handled_by: 'rotation',
    handled_at: '2026-12-22T11:00:00Z', last_seen: '2026-12-24T11:00:00Z' }
  const newer: Exposure = { ...base, id: 'newer', status: 'handled', handled_by: 'tester@example.test',
    handled_at: '2026-12-23T11:00:00Z' }
  assert.deepEqual(handledHistory([base, older, newer]), [newer, older])
  assert.deepEqual(handledHistory([base]), [])
})
