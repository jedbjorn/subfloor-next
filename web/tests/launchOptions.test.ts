import { test } from 'node:test'
import assert from 'node:assert/strict'
import { allKinds, cardLine, carried, kindsFor, openProposal, otherSwitches, proposed, summary, switchFields, type LaunchProposal } from '../src/launchOptions.ts'

const fix: LaunchProposal = { kind: 'quick-fix', request: 'Correct the total.' }

test('the summary says who does what and where', () => {
  const base = { review: false, plan: false, units: 1, drive: false, here: true }
  assert.equal(summary({ ...base, kind: 'quick-fix' }), 'DEV builds it, in this chat.')
  assert.equal(summary({ ...base, kind: 'mini-sprint', review: true, drive: true }),
    'DEV builds, REV reviews with Live drive and PLN concludes, in this chat.')
  assert.equal(summary({ ...base, kind: 'sprint', review: true, plan: true, units: 3, here: false }),
    'PLN plans, DEV builds up to 3 units, REV reviews and PLN reports, in a new DEV chat.')
  assert.equal(summary({ ...base, kind: 'sprint', review: true }), 'DEV builds and REV reviews, in this chat.')
  assert.equal(summary({ ...base, kind: 'sprint' }), 'DEV builds, in this chat.')
})

test('a chat starts what its role can, a page anything', () => {
  for (const team of [true, false]) {
    assert.deepEqual(kindsFor('DEV', team), ['quick-fix'])
    assert.deepEqual(kindsFor('ADM', team), ['quick-fix'])
    assert.deepEqual(kindsFor('REV', team), [])
  }
  assert.deepEqual(kindsFor('PLN', true), ['mini-sprint', 'sprint'])
  assert.deepEqual(kindsFor('PLN', false), ['mini-sprint'])
  assert.deepEqual(allKinds(true), ['quick-fix', 'mini-sprint', 'sprint'])
  assert.deepEqual(allKinds(false), ['quick-fix', 'mini-sprint'])
})

test('a grant is on only with the person\'s words', () => {
  assert.equal(proposed(undefined, 'merge'), undefined)
  assert.equal(proposed(fix, 'merge'), undefined)
  assert.equal(proposed({ ...fix, suggested: ['merge'] }, 'merge'), false)
  assert.equal(proposed({ ...fix, grants: { merge: 'merge them' } }, 'merge'), true)
  // The host never saves a grant under options. Were one there, it still would not count.
  assert.equal(proposed({ ...fix, options: { merge: true, live_drive: true, repair: false } }, 'merge'), undefined)
  assert.equal(proposed({ ...fix, options: { live_drive: true, repair: false } }, 'live_drive'), true)
  assert.equal(proposed({ ...fix, options: { live_drive: true, repair: false } }, 'repair'), false)
  assert.deepEqual(carried({ ...fix, grants: { merge: 'merge them' } }, { merge: true }),
    [{ key: 'merge', label: 'Merge approved units', said: 'merge them' }])
  assert.deepEqual(carried({ ...fix, grants: { merge: 'merge them' } }, { merge: false }), [])
})

test('a switch this build does not know is a plain checkbox, off until the person turns it on', () => {
  // YOLO is a row of the list: drawn for reviewed work only, never on by a role's word.
  assert.deepEqual(otherSwitches('sprint').map(row => row.key), ['yolo'])
  assert.deepEqual(otherSwitches('sprint', undefined, false), [])
  assert.deepEqual(otherSwitches('quick-fix'), [])
  assert.equal(proposed({ ...fix, kind: 'sprint', options: { yolo: true } }, 'yolo'), undefined)
  assert.deepEqual(switchFields('mini-sprint', { yolo: true }), { yolo: true })
  assert.deepEqual(switchFields('mini-sprint', { yolo: true }, undefined, false), {})
  const carriedOver: LaunchProposal = { ...fix, kind: 'sprint', suggested: ['no_stops'], grants: { deep_check: 'check it deeply' } }
  const rows = otherSwitches('sprint', carriedOver)
  assert.deepEqual(rows.map(row => [row.key, row.label, row.grant]),
    [['yolo', 'YOLO', true], ['deep_check', 'Deep check', true], ['no_stops', 'No stops', true]])
  assert.equal(proposed(carriedOver, 'no_stops'), false)
  assert.equal(proposed(carriedOver, 'deep_check'), true)
  assert.deepEqual(switchFields('sprint', { no_stops: false, deep_check: true }, carriedOver), { deep_check: true })
  assert.deepEqual(switchFields('sprint', { no_stops: true, deep_check: true, other: true }, carriedOver), { deep_check: true, no_stops: true })
})

test('the card shows one line and the chat\'s open proposal is its latest unanswered one', () => {
  assert.equal(cardLine({ ...fix, request: 'First line.\nSecond line.' }), 'First line.')
  assert.equal(cardLine({ ...fix, request: 'x'.repeat(200) }).length, 90)
  assert.equal(cardLine({ kind: 'sprint', request: '', feature: { id: 'f', number: 2, title: 'Tax line' } }), 'Tax line')
  const turn = (launch?: LaunchProposal) => ({ launch })
  const waiting = turn(fix)
  assert.equal(openProposal([turn(), waiting, turn()]), waiting)
  assert.equal(openProposal([waiting, turn({ ...fix, launched: { id: 'r', conversation_id: 'c', kind: 'build' } })]), undefined)
  assert.equal(openProposal([turn({ ...fix, replaced: true })]), undefined)
  assert.equal(openProposal([turn()]), undefined)
})
