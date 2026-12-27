import { test } from 'node:test'
import assert from 'node:assert/strict'
import { describe, groups, type ProjectActivity } from '../src/activitySignals.ts'
import type { AttentionItem } from '../src/attention.ts'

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
