import { test } from 'node:test'
import assert from 'node:assert/strict'
import { decisionDetails, recordLabel, recordNote, recordVerb } from '../src/records.ts'

test('a turn names each record it changed by number and title', () => {
  const flag = { kind: 'flag', id: 'f', action: 'opened', number: 8, title: 'Save times out', detail: '', role: 'DEV' } as const
  assert.equal(recordVerb(flag) + ' ' + recordLabel(flag), 'Opened Flag #8 · Save times out')
  const spec = { kind: 'document', number: 4, title: 'Login' } as const
  assert.equal(recordLabel(spec, new Set(['s']), 's'), 'Spec #4 · Login')
  assert.equal(recordLabel(spec), 'Doc #4 · Login')
  assert.equal(recordLabel({ kind: 'decision', number: null, title: 'Use one queue' }), 'Decision Number unavailable · Use one queue')
})

test('moves say from where, proposals that they wait for an admin', () => {
  assert.equal(recordNote({ action: 'moved', detail: 'from next to in_progress' }), 'from next to in progress')
  assert.equal(recordNote({ action: 'proposed', detail: '' }), 'awaits an admin')
  assert.equal(recordNote({ action: 'resolved', detail: 'Raised the limit' }), '')
})

test('a submitted decision reads as it stands now', () => {
  const at = (action: 'asked' | 'noted' | 'proposed', decision: object) =>
    ({ action, detail: action === 'noted' ? 'replaces #4' : '', decision: { status: 'proposed', outcome: action === 'noted' ? 'noted' : 'asked', ...decision } }) as const
  const says = (write: Parameters<typeof recordNote>[0]) => [recordVerb(write), recordNote(write)].filter(Boolean).join(' · ')
  assert.equal(says(at('asked', { waiting: true })), 'Your call')
  assert.equal(says(at('asked', { ended: 'accepted' })), 'Accepted')
  assert.equal(says(at('asked', { ended: 'refused' })), 'Dismissed')
  assert.equal(says(at('noted', { ended: 'noted', can_undo: true })), 'Noted · replaces #4')
  // While it can be undone, the filing under it names what it replaced.
  assert.equal(says(at('noted', { ended: 'noted', can_undo: true, replaces: [{ id: 'd', number: 4, title: 'Old' }] })), 'Noted')
  assert.equal(says(at('noted', { ended: 'undone' })), 'Undone')
  assert.equal(says(at('proposed', {})), 'Proposed · awaits an admin')
  assert.equal(says(at('proposed', { ended: 'accepted' })), 'Accepted')
})

test('percentages show in the details, or why there are none', () => {
  assert.equal(decisionDetails({ status: 'proposed', outcome: 'asked', lasting: 93, score: 88 }),
    'Jev: 93% a lasting decision, 88% that all of it is right.')
  assert.equal(decisionDetails({ status: 'proposed', outcome: 'asked', unjudged: 'timeout' }), 'Jev took too long.')
})
