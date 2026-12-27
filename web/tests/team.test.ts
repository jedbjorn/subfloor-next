import { test } from 'node:test'
import assert from 'node:assert/strict'
import { agentState, drainNotice, seatLabel, teamSizes } from '../src/team.ts'
import type { AgentTask, AgentWork, Seat } from '../src/api.ts'

const seat = (role: Seat['role'], lane: number, busy = false, state: Seat['state'] = 'open'): Seat => ({ role, lane, busy, state })
const small = [seat('PLN', 1), seat('DEV', 1, true), seat('DEV', 2, true), seat('REV', 1)]

test('modes give their seats', () => {
  assert.deepEqual(teamSizes.small, { PLN: 1, DEV: 2, REV: 1 })
  assert.deepEqual(teamSizes.large, { PLN: 2, DEV: 4, REV: 3 })
  assert.deepEqual(teamSizes.solo, { PLN: 1, DEV: 1, REV: 1 })
})

test('a smaller team says what drains and lets running work finish', () => {
  assert.equal(drainNotice({ seats: small }, 'solo'), 'DEV 2 finishes its work, then closes. Chats stay.')
  assert.equal(drainNotice({ seats: small }, 'small'), '')
  assert.equal(drainNotice({ seats: small }, 'large'), '')
  const large = [seat('PLN', 1), seat('PLN', 2, true), seat('DEV', 3, true), seat('DEV', 4), seat('REV', 2), seat('REV', 3)]
  assert.equal(drainNotice({ seats: large }, 'small'),
    'PLN 2 and DEV 3 finish their work, then close. Closes DEV 4, REV 2 and REV 3. Chats stay.')
})

test('chats name their seat only where the role has more than one', () => {
  assert.equal(seatLabel({ seats: small }, 'DEV', 2), 'DEV 2')
  assert.equal(seatLabel({ seats: small }, 'REV', 1), 'REV 1')
  assert.equal(seatLabel({ seats: small }, 'DEV', null), 'DEV')
  assert.equal(seatLabel({ seats: small }, 'ADM'), 'ADM')
})

test('the assigned turn supplies the work while the waiting chat stays queued', () => {
  const running = { id: 'sprint', conversation_id: 'sprint-chat', title: 'Rounding', kind: 'sprint' as const, stage: 'repair' }
  const next = { id: 'ask', conversation_id: 'other-chat', title: 'Totals', kind: 'ask' as const }
  const data = {
    project_id: 'mine',
    projects: [{ id: 'mine', seats: small }],
    agent_work: [
      { role: 'DEV' as const, lane: 2, work: running, next, queued: 1, paused: 0 },
      { role: 'PLN' as const, lane: 1, next, queued: 2, paused: 0 },
    ],
  }
  const two = agentState(data, 'DEV', 2)
  assert.equal(two.available, false)
  assert.equal(two.label, 'Working · 1 queued')
  assert.equal(two.detail, 'Repair · Rounding')
  assert.equal(two.signal, 'running')
  assert(two.stripe)
  assert.equal(two.work?.id, running.id)
  assert.equal(two.next?.id, next.id)
  const one = agentState(data, 'DEV', 1)
  assert.equal(one.label, 'Busy')
  assert.equal(one.detail, '')
  assert.equal(one.queued, 0)
  assert.equal(one.signal, undefined)
  const wait = agentState(data, 'PLN', 1)
  assert.equal(wait.label, '2 queued')
  assert.equal(wait.busy, false)
  assert.equal(wait.work, undefined)
  assert.equal(wait.signal, undefined)
  assert.equal(agentState(data, 'REV', 1).label, 'Available')
  assert.equal(agentState(data, 'DEV', 3).available, false)
})

test('one mark across chats, with the stripe reserved for the active sprint participant', () => {
  const task: AgentTask = { id: 'one', conversation_id: 'a', title: 'Update invoices', kind: 'mini', stage: 'develop' }
  const assignment: AgentWork = {
    role: 'DEV', lane: 2, work: task, queued: 0, paused: 1, results: 2,
    request: { ...task, kind: 'question', conversation_id: 'b' },
    result: { ...task, kind: 'file', conversation_id: 'c' },
  }
  const data = { project_id: 'this', projects: [{ id: 'this', seats: small }], agent_work: [assignment] }
  const show = (signal?: string, stripe = false) => {
    const state = agentState(data, 'DEV', 2)
    assert.deepEqual([state.signal, state.stripe], [signal, stripe])
    assert.equal(agentState(data, 'DEV', 1).signal, undefined)
    assert.equal(agentState(data, 'REV', 1).signal, undefined)
  }
  show('needs')
  delete assignment.request
  show('result')
  assignment.results = 1
  show('result')
  assignment.results = 0
  delete assignment.result
  show('paused')
  assignment.paused = 0
  show('running', true)
  task.kind = 'sprint'
  show('running', true)
  task.kind = 'build'
  show('running')
  delete assignment.work
  show()
})
