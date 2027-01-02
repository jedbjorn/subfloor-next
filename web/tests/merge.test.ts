import { test } from 'node:test'
import assert from 'node:assert/strict'
import { grantedBy, mergeChip, mergeCommand, mergedLine, waitLine, type MergeView, mergeWords, needsPerson, yourMerge } from '../src/merge.ts'
import { runState, unitRunState } from '../src/statusMap.ts'
import type { UnitRun } from '../src/api.ts'

const grant = { id: 'g', kind: 'pr' as const, by: 'local', by_owner: true, via: 'button' as const, at: 1 }
const view = (patch: Partial<MergeView>): MergeView => ({ grant, wait: null, reason: null, merge: null, ...patch })

test('the merge command is exact, like the server parser', () => {
  for (const [text, n] of [['merge #12', 12], ['Merge #7.', 7], ['  /merge 3!  ', 3], ['/MERGE #44', 44]] as const) {
    assert.equal(mergeCommand(text), n, text)
  }
  for (const text of ['merge 12', 'merge #0', 'merge #012', 'please merge #12', 'merge #12 now', 'merge #12\nok',
    'merge\u00a0#12', 'merge\t#12', 'merge #12?', '/merge', 'merge#12', '/merge 1234567890', "Sure, I'll merge #12."]) {
    assert.equal(mergeCommand(text), undefined, JSON.stringify(text))
  }
})

test('who granted the merge', () => {
  assert.equal(grantedBy(view({})), 'by you')
  assert.equal(grantedBy(view({ grant: { ...grant, by_owner: false, by: 'admin' } })), 'by admin')
  assert.equal(grantedBy(view({ grant: { ...grant, kind: 'sprint', via: 'launch' } })), 'by sprint launch')
  assert.equal(grantedBy(view({ grant: null })), undefined)
})

test('waiting is motion; approval on GitHub needs you; nothing is red', () => {
  const cases: [MergeView['wait'], string, string][] = [
    ['paused', 'waiting', 'Paused · not merging'],
    ['review', 'waiting', 'Waiting for REV'],
    ['checks_running', 'waiting', 'Waiting for checks'],
    ['checks_failed', 'waiting', 'Checks failed · waiting for green'],
    ['approval', 'you', 'Needs your approval on GitHub'],
    ['blocked', 'you', 'Blocked on GitHub · approve it or check its rules'],
    ['behind', 'waiting', 'Behind the base branch · waiting for a sync'],
    ['conflicted', 'waiting', 'Conflicts with the base branch · waiting for a fix'],
    ['head_moved', 'warning', 'Head changed since approval · not merging'],
  ]
  for (const [wait, state, label] of cases) assert.deepEqual(waitLine(view({ wait })), { state, label })
  assert.deepEqual(waitLine(view({ wait: 'rule', reason: 'Signed commits' })),
    { state: 'waiting', label: 'Blocked by a repository rule · Signed commits' })
  for (const wait of ['checks_running', 'checks_failed', 'approval', 'blocked', 'rule', 'behind', 'conflicted', 'head_moved', 'github',
    'closed', 'binding', 'authority', 'approval_changed', 'refused', 'paused'] as const) {
    assert.notEqual(waitLine(view({ wait }))?.state, 'failed', wait)
  }
  assert.equal(waitLine(view({ grant: null })), undefined)
})

test('after the merge', () => {
  const merged = (patch: Partial<NonNullable<MergeView['merge']>>) => view({ merge: {
    state: 'merged', sha: 'abc1234def', at: 1, by_host: true, branch_deleted: true, checkout: 'updated', note: null,
    integration: { id: 'i', status: 'passed' }, ...patch } })
  assert.deepEqual(mergedLine(merged({}))!.parts.map(p => p.label), ['Merged abc1234', 'Checkout updated', 'Integration ✓'])
  assert.deepEqual(mergedLine(merged({ checkout: 'dirty', integration: null }))!.parts.map(p => p.label),
    ['Merged abc1234', 'Server checkout not updated (local changes)'])
  assert.equal(waitLine(merged({})), undefined)
  assert.deepEqual(mergeChip(merged({})), { state: 'done', label: 'Merged' })
  assert.deepEqual(mergeChip(view({ wait: 'approval' })), { state: 'you', label: 'Approve on GitHub' })
  assert.deepEqual(mergeChip(view({ wait: 'paused' })), { state: 'waiting', label: 'Paused' })
  assert.equal(mergeChip(view({ grant: null })), undefined)
})

test('a merge waiting for the vault uses the server message', () => {
  const held = 'Waits for the vault password'
  const paused = view({ held, merge: {
    state: 'merging', sha: null, at: null, by_host: true, branch_deleted: false, checkout: null, note: null, integration: null,
  } })
  const line = { state: 'waiting', label: held }
  assert.deepEqual(waitLine(paused), line)
  assert.deepEqual(mergeChip(paused), line)
})

test('a merge that waits for the person says for what', () => {
  assert.equal(mergeWords({ wait: 'yours' }), 'Ready to merge')
  assert.equal(mergeWords({ wait: 'approval' }), 'Needs your approval on GitHub')
  assert(yourMerge({ state: 'open', merge: view({ grant: null }) }))
  assert(!yourMerge({ state: 'open', merge: view({}) }) && !yourMerge({ state: 'merged', merge: view({ grant: null }) }))
})

test('units side by side read by what they do or wait for', () => {
  const unit = (patch: Partial<UnitRun>): UnitRun => ({ unit: 1, order: 1, title: 'x', kind: 'build', state: 'active', status: 'running', ...patch })
  const cases: [Partial<UnitRun>, boolean, string, string][] = [
    [{ stage: 'development' }, false, 'working', 'Building'],
    [{ stage: 'review', rounds: 2 }, false, 'review', 'Review · round 2'],
    [{ status: 'verified' }, true, 'you', 'Ready to merge'],
    [{ status: 'verified' }, false, 'waiting', 'Approved'],
    [{ status: 'blocked', stage: 'limited' }, false, 'waiting', 'Paused'],
    [{ status: 'blocked', question: 'Which?' }, false, 'you', 'Question for you'],
    [{ state: 'pending', status: undefined }, false, 'waiting', 'Not started'],
    [{ state: 'stopped', status: 'failed' }, false, 'blocked', 'Stopped'],
    [{ state: 'done', status: 'verified' }, false, 'done', 'Done'],
  ]
  for (const [patch, yours, state, label] of cases) assert.deepEqual(unitRunState(unit(patch), yours), { state, label })
})

test('a finished pull request is yours until you said merge; CI and a queue are not', () => {
  const pr = (merge: MergeView | null) => ({ state: 'open', merge })
  assert.equal(needsPerson(pr(view({ grant: null }))), true)
  assert.equal(needsPerson(pr(view({ wait: 'approval' }))), true)
  assert.equal(needsPerson(pr(view({ wait: 'blocked' }))), true)
  assert.equal(needsPerson(pr(view({ wait: 'checks_running' }))), false)
  assert.equal(needsPerson(pr(view({ wait: 'paused' }))), false)
  assert.equal(needsPerson(pr(view({}))), false)
  assert.equal(needsPerson({ state: 'closed', merge: view({ grant: null }) }), false)
  assert.equal(runState('running', { stage: 'merging', merge: true }), 'you')
  assert.equal(runState('running', { stage: 'merging' }), 'waiting')
})
