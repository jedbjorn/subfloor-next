import { test } from 'node:test'
import assert from 'node:assert/strict'
import { describe, groups, type ProjectActivity } from '../src/activitySignals.ts'
import type { AttentionItem } from '../src/attention.ts'

test('merge waits explain the specific action required', () => {
  const reason = (detail: string) => describe('needs', { detail })
  assert.equal(reason('machine_wait'), 'Waiting for a busy box')
  assert.equal(reason('merge'), 'Ready to merge')
  assert.equal(reason('merge_approval'), 'Needs your approval on GitHub')
  assert.equal(reason('merge_blocked'), 'Blocked on GitHub')
  assert.equal(reason('merge_overlaps'), 'Look before you merge: the default branch changed the same files')
  assert.equal(reason('merge_answered'), 'Look before you merge: your answer came after the review')
})

test('projects keep all groups and distinct deliveries, even from the same agent', () => {
  const project: ProjectActivity = {
    needs: { total: 2, items: [{ role:'PLN', lane:1, detail:'question' }, { role:'REV', lane:2, detail:'question' }] },
    failed: { total: 1, items: [{ detail:'job' }] },
    result: { total: 2, items: [{ role:'PLN', lane:1, detail:'file' }, { role:'PLN', lane:1, detail:'spec' }] },
    running: { total: 1, items: [{ detail:'sprint', stage:'review', role:'REV', lane:1 }] },
  }
  const files: AttentionItem = { area:'evidence', level:'amber', source:'feature',
    evidence: { feature:'f', number:1, title:'Invoice', files:3, bytes:20 } }
  const rows = groups(project, [files, files])
  assert.deepEqual(rows.map(r => [r.state, r.total]), [['needs',2], ['failed',1], ['result',2], ['running',1], ['files',1]])
  assert.deepEqual(rows[0].lines, ['PLN 1 · Waiting for your answer', 'REV 2 · Waiting for your answer'])
  assert.deepEqual(rows[1].lines, ['Background job · Failed'])
  assert.deepEqual(rows[2].lines, ['PLN 1 · New file', 'PLN 1 · Saved spec'])
  assert.deepEqual(rows[3].lines, ['REV 1 · Sprint · Review'])
  assert.equal(describe('paused', { detail:'mini', stage:'repair' }), 'Mini-sprint · Repair · Paused')
  assert.deepEqual(groups(undefined, []), [])
})

test('an audit is one signal: good news, a failure or a leak', () => {
  const audit = (level: 'green' | 'amber' | 'red') => groups(undefined, [{ area: 'audit', source: 'x', level, project: 'a' }])
  assert.deepEqual(audit('green'), [{ state: 'audit', label: 'Audit found nothing', total: 1, lines: ['Audit found nothing'], good: true }])
  assert.equal(audit('amber')[0].label, 'Audit failed')
  assert.equal(audit('red')[0].urgent, true)
})
