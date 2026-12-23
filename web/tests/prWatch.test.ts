import { test } from 'node:test'
import assert from 'node:assert/strict'
import { checksLine, chip, headline, heartbeat, notes, problemLine, stands, type PullWatch } from '../src/prWatch.ts'

const base: PullWatch = {
  number: 7, state: 'open', draft: true, reviewed: true, head: 'a'.repeat(40), head_moved: false,
  checks: { state: 'pending', total: 5, done: 3, failing: [] },
  mergeable: null, checked_at: 1, next_check_at: 2, problem: null,
}
const time = (ms: number) => ms === 1 ? '14:02' : ms === 2 ? '14:05' : '?'
const watch = (patch: Partial<PullWatch>): PullWatch => ({ ...base, ...patch })

test('checks: pending is motion, red is a failed check, none has no mark', () => {
  assert.deepEqual(checksLine(base), { state: 'working', label: 'Checks running · 3 of 5' })
  assert.deepEqual(checksLine(watch({ checks: { state: 'pending', total: 0, done: 0, failing: [] } })),
    { state: 'waiting', label: 'Waiting for checks' })
  assert.deepEqual(checksLine(watch({ checks: { state: 'red', total: 2, done: 2, failing: ['Lint', 'Tests'] } })),
    { state: 'failed', label: 'Checks failed · Lint, Tests' })
  assert.deepEqual(checksLine(watch({ checks: { state: 'green', total: 2, done: 2, failing: [] } })),
    { state: 'done', label: 'Checks passed' })
  assert.deepEqual(checksLine(watch({ checks: { state: 'none', total: 0, done: 0, failing: [] } })),
    { label: 'No checks on this PR' })
})

test('GitHub problems: waiting is never red, lost access is the triangle', () => {
  assert.equal(problemLine(base, time), undefined)
  assert.deepEqual(problemLine(watch({ problem: { kind: 'unreachable', since: 1 } }), time),
    { state: 'offline', label: 'GitHub unreachable since 14:02 · Retrying' })
  assert.deepEqual(problemLine(watch({ problem: { kind: 'rate_limited', since: 1 } }), time),
    { state: 'waiting', label: 'GitHub rate limit · Next check 14:05' })
  assert.equal(problemLine(watch({ problem: { kind: 'access_lost', since: 1 } }), time)?.state, 'you')
  for (const kind of ['unreachable', 'rate_limited', 'access_lost'] as const) {
    assert.notEqual(problemLine(watch({ problem: { kind, since: 1 } }), time)?.state, 'failed')
    assert.notEqual(chip(watch({ problem: { kind, since: 1 } })).state, 'failed')
  }
})

test('merged, closed, moved head, mergeable state and heartbeat', () => {
  assert.deepEqual(headline(watch({ state: 'merged' })), { state: 'done', label: 'Pull request merged' })
  assert.deepEqual(headline(watch({ state: 'closed' })), { state: 'stopped', label: 'Pull request closed' })
  assert.deepEqual(headline(base), { state: 'done', label: 'Pull request open' })
  assert.deepEqual(headline(watch({ reviewed: false })), { state: 'waiting', label: 'Draft pull request · not reviewed' })
  // An ordinary PR, where GitHub has no drafts, is not a reviewed one.
  assert.deepEqual(headline(watch({ reviewed: false, draft: false })), { state: 'waiting', label: 'Pull request · not reviewed' })
  assert.equal(stands(watch({ reviewed: false })), 'Draft · Not reviewed')
  assert.equal(stands(watch({ reviewed: false, draft: false })), 'Open · Not reviewed')
  assert.equal(stands(watch({ draft: false })), 'Ready for review')
  assert.equal(stands(base), 'Draft')
  assert.deepEqual(notes(watch({ reviewed: false, head_moved: true })).map(n => n.label), ['New commits on GitHub'])
  assert.deepEqual(notes(watch({ head_moved: true, mergeable: 'dirty' })).map(n => n.label),
    ['New commits on GitHub since approval', 'Merge conflicts'])
  assert.deepEqual(notes(watch({ state: 'merged', head_moved: true })), [])
  assert.equal(heartbeat(base, time), 'Checked 14:02')
  assert.equal(heartbeat(watch({ checked_at: null }), time), 'Not checked yet')
})

test('the chip fits a status label', () => {
  const labels = [
    chip(base), chip(watch({ state: 'merged' })), chip(watch({ state: 'closed' })),
    chip(watch({ problem: { kind: 'access_lost', since: 1 } })),
    chip(watch({ checks: { state: 'red', total: 1, done: 1, failing: ['x'.repeat(100)] } })),
  ]
  assert.deepEqual(labels.map(l => l.label), ['CI 3/5', 'Merged', 'Closed', 'GitHub access lost', 'CI failed'])
  assert.ok(labels.every(l => l.label.length <= 26))
})
