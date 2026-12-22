import { test } from 'node:test'
import assert from 'node:assert/strict'
import { direct, needsSetup, repairLimit, sprintPin } from '../src/deliveryDefaults.ts'
import type { Project } from '../src/api.ts'

test('automatic repair is on or off, a saved two reads as on and Live drive always repairs', () => {
  assert.deepEqual([0, 1, 2].map(limit => repairLimit(limit as 0 | 1 | 2, false)), [0, 1, 1])
  assert.deepEqual([0, 1, 2].map(limit => repairLimit(limit as 0 | 1 | 2, true)), [1, 1, 1])
  assert.equal(direct.repairs, 0)
  const project = { verify: 'check', live_drive: '' } as Project
  assert(!needsSetup(project, false))
  assert(needsSetup(project, true))
  assert(needsSetup({ ...project, verify: ' ', live_drive: 'play' }, true))
  assert(!needsSetup({ ...project, live_drive: 'play' }, true))
})

test('an explicit lead carries only its own resolved role into a new sprint', () => {
  const lead = { provider: 'codex' as const, model: 'project-model', effort: 'high' }
  const selection = { workload: 'medium' as const, provider: lead.provider }
  assert.deepEqual(sprintPin('ADM', selection, lead), {})
  assert.deepEqual(sprintPin('PLN', { workload: 'medium' }, lead), {})
  assert.deepEqual(sprintPin('PLN', selection, lead), { PLN: { workload: 'big', ...lead } })
  const previous = { ...lead, override: true, fallback: null, id: 'previous-run' }
  assert.deepEqual(sprintPin('DEV', { workload: 'quick', previous }, lead), { DEV: { workload: 'big', ...lead } })
  assert.deepEqual(sprintPin('REV', { workload: 'big', previous: { ...previous, override: false } }, lead), {})
})
