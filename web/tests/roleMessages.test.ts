import { test } from 'node:test'
import assert from 'node:assert/strict'
import { allowCommand, messageState, party, stalledLine } from '../src/roleMessages.ts'
import type { RoleMessage } from '../src/api.ts'

const sent = (patch: Partial<RoleMessage>): RoleMessage => ({
  id: 'm', thread_id: 't', place: 'sent', kind: 'escalation', body: 'Need a VM', created_at: '',
  from_role: 'DEV', to_role: 'ADM', ...patch,
})

test('the permission command is exact, like the server parser', () => {
  for (const text of ['allow adm dev', 'Allow ADM DEV', '/allow adm dev', '  allow  adm dev. ']) {
    assert.equal(allowCommand(text), true, text)
  }
  for (const text of ['', 'allow adm', 'allow adm dev now', 'please allow adm dev', 'allow adm dev\nok',
    '`allow adm dev`', 'allow\tadm dev', 'allow adm dev!', 'allow adm devops']) {
    assert.equal(allowCommand(text), false, JSON.stringify(text))
  }
})

test('where a sent message stands', () => {
  assert.deepEqual(messageState(sent({ pending: true })), { state: 'waiting', label: 'Waiting for ADM' })
  assert.deepEqual(messageState(sent({ woke: true, to_role: 'OPS' })), { state: 'waiting', label: 'DevOps is on it' })
  assert.deepEqual(messageState(sent({ woke: true, reply: { kind: 'done', body: 'x', created_at: '', from_role: 'ADM' } })),
    { state: 'done', label: 'Answered' })
  assert.equal(messageState(sent({ held: 'hops' }))?.state, 'you')
  assert.equal(messageState(sent({ kind: 'info' })), undefined)
  assert.equal(messageState(sent({ place: 'woke' })), undefined)
  assert.equal(party('OPS'), 'DevOps')
  assert.equal(party('ADM', undefined, 'Calculator', true), 'ADM · Calculator')
  assert.equal(party('DEV', 2), 'DEV 2')
})

test('the hop limit line', () => {
  assert.equal(stalledLine({ thread_id: 't', subject: 'Runner image', hops: 6, roles: ['ADM', 'OPS'], created_at: '' }),
    'ADM and DevOps went back and forth 6 times on “Runner image”.')
})
