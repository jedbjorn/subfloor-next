import { test } from 'node:test'
import assert from 'node:assert/strict'
import { direct, needsSetup, repairLimit, sprintPin } from '../src/deliveryDefaults.ts'
import type { Project } from '../src/api.ts'

test('Live drive includes a repair and keeps an existing two-repair allowance', () => {
  for (const limit of [0, 1, 2] as const) {
    assert.equal(repairLimit(limit, false), limit)
    assert.equal(repairLimit(limit, true), limit || 1)
  }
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
