import { test } from 'node:test'
import assert from 'node:assert/strict'
import { cuts, glyphs, shapes } from '../src/lib/ui/status/icons.ts'
import { mostSerious, states, type StatusState } from '../src/lib/ui/status/states.ts'
import {
  activityState, checkStates, columnStates, combine, connectionStates, jobStates, keyCheckStates, linkState,
  machineState, runState, settingsState,
} from '../src/statusMap.ts'

const all = Object.keys(states) as StatusState[]

test('a state is a glyph or a sign, never both, and every drawing exists', () => {
  for (const name of all) {
    const state = states[name]
    assert.equal(!!state.glyph, !state.shape, name)
    if (state.shape) assert(shapes[state.shape] && cuts[state.shape], name)
    else if (state.glyph !== 'working') assert(glyphs[state.glyph!], name)
  }
})

test('only what wants a person is a sign: a triangle waits on you, a stop sign is blocked', () => {
  assert.deepEqual(all.filter(name => states[name].level === 'attention'), ['you', 'blocked'])
  assert.deepEqual([states.you.shape, states.you.tone], ['triangle', 'warn'])
  assert.deepEqual([states.blocked.shape, states.blocked.tone], ['stop', 'stop'])
})

test('a warning is a plain amber glyph and offline is never red', () => {
  assert.deepEqual([states.warning.level, states.warning.tone, states.warning.shape], ['motion', 'warn', undefined])
  assert.deepEqual([states.offline.level, states.offline.tone], ['motion', 'warn'])
  assert.equal(linkState(false), 'offline')
  for (const value of Object.values(connectionStates)) assert.notEqual(states[value].tone, 'stop')
  assert.equal(keyCheckStates.unreachable, 'offline')
})

test('finished work is quiet', () => {
  for (const name of ['done', 'locked', 'connected', 'stopped'] as const) {
    assert.deepEqual([states[name].level, states[name].tone], ['settled', 'settled'], name)
  }
  assert.equal(runState('complete'), 'done')
  assert.equal(runState('verified'), 'done')
  assert.equal(runState('cancelled'), 'stopped')
  assert.equal(activityState('green'), 'done')
  assert.equal(columnStates.Finished, 'done')
})

test('a review check-in waits on the operator: needs you, never the red stop', () => {
  assert.equal(runState('blocked', { checkin: true }), 'you')
  assert.equal(runState('blocked'), 'blocked')
  assert.equal(runState('blocked', { checkin: true, past: true }), 'failed')
})

test('the most serious of several statuses wins', () => {
  assert.equal(mostSerious(), undefined)
  assert.equal(mostSerious(undefined, false, 'done'), 'done')
  assert.equal(mostSerious('done', 'working'), 'working')
  assert.equal(mostSerious('working', 'returned', 'warning'), 'warning')
  assert.equal(mostSerious('warning', 'failed'), 'failed')
  assert.equal(mostSerious('failed', 'you'), 'you')
  assert.equal(mostSerious('you', 'blocked'), 'blocked')
  assert.equal(mostSerious('blocked', 'you', 'done'), 'blocked')
})

test('one status per row: the rest goes in the name, and detail stays out of the label', () => {
  assert.equal(combine(), undefined)
  assert.equal(combine(false, '', null, undefined, 0), undefined)
  assert.deepEqual(combine(['done', 'Key works', 'just now']), { state: 'done', label: 'Key works', name: 'Key works · just now' })
  assert.deepEqual(combine(['done', 'Key works', '3 min ago'], ['warning', 'Expires in 5 days']),
    { state: 'warning', label: 'Expires in 5 days', name: 'Expires in 5 days · Key works · 3 min ago' })
  assert.deepEqual(combine(['you', 'Needs a value'], ['blocked', 'Expired']),
    { state: 'blocked', label: 'Expired', name: 'Expired · Needs a value' })
})

test('a run maps to one state', () => {
  assert.equal(runState('queued'), 'waiting')
  assert.equal(runState('running'), 'working')
  assert.equal(runState('running', { stage: 'review' }), 'review')
  assert.equal(runState('running', { stage: 'repair' }), 'returned')
  assert.equal(runState('running', { question: true }), 'you')
  assert.equal(runState('running', { jobs: true }), 'waiting')
  assert.equal(runState('running', { stopping: true }), 'waiting')
  // A stop wants a person; the same stop earlier in a log is history.
  assert.equal(runState('failed'), 'blocked')
  assert.equal(runState('blocked'), 'blocked')
  assert.equal(runState('failed', { past: true }), 'failed')
  assert.equal(runState('blocked', { past: true }), 'failed')
  // Reconnecting: live work is the last known state, drawn offline. Finished work stays finished.
  assert.equal(runState('running', { stale: true }), 'offline')
  assert.equal(runState('queued', { stale: true, question: true }), 'offline')
  assert.equal(runState('verified', { stale: true }), 'done')
})

test('settings, activity, jobs, checks and machines', () => {
  assert.deepEqual((['red', 'amber', 'blue', 'green', 'none'] as const).map(settingsState),
    ['blocked', 'warning', undefined, undefined, undefined])
  assert.deepEqual((['red', 'amber', 'blue', 'green', 'none'] as const).map(activityState),
    ['blocked', 'you', 'working', 'done', undefined])
  assert.deepEqual([jobStates.succeeded, jobStates.failed, jobStates.cancelled, jobStates.lost], ['done', 'failed', 'stopped', 'failed'])
  assert.deepEqual([checkStates.passed, checkStates.failed, checkStates.blocked, checkStates.skipped], ['done', 'failed', 'blocked', 'stopped'])
  assert.deepEqual([machineState(true), machineState(false), machineState(null), machineState(true, true)],
    ['connected', 'offline', 'waiting', 'working'])
})
