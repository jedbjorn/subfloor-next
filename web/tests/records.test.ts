import { test } from 'node:test'
import assert from 'node:assert/strict'
import { memoryReceipt, recordLabel, recordNote, recordVerb } from '../src/records.ts'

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

test('chat receives a short status for decisions and preferences', () => {
  const write = { kind: 'decision', title: 'Private context', number: 12 } as const
  assert.equal(memoryReceipt(write), 'Decision submitted')
  assert.equal(memoryReceipt(write, { status: 'proposed', deferred: false }), 'Decision submitted')
  assert.equal(memoryReceipt(write, { status: 'proposed', deferred: true }), 'Decision deferred')
  assert.equal(memoryReceipt(write, { status: 'active', deferred: true }), 'Decision logged')
  assert.equal(memoryReceipt({ kind: 'preference' }), 'Preference logged')
  assert.equal(memoryReceipt({ kind: 'document' }), '')
})
