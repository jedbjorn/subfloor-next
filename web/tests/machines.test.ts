import { test } from 'node:test'
import assert from 'node:assert/strict'
import { kinds, registration, requirements, needsSharedRunner, type Environment, type MachineRequest } from '../src/environments.ts'

test('every registered machine is a tailnet device', () => {
  assert.deepEqual(Object.keys(kinds), ['local', 'tailscale'])
  assert.equal(registration('windows').kind, 'tailscale')
  assert.equal(registration().platform, 'linux')
})

test('a request kind only describes what is asked for', () => {
  const ask = (kind: MachineRequest['kind']) => requirements({ kind, platform: 'linux', packs: [] } as unknown as MachineRequest)
  assert.equal(ask('vm'), 'Linux VM')
  assert.equal(ask('tailscale'), 'Linux machine')
})

test('setup guidance follows shared runner and Linux sandbox repair eligibility', () => {
  const box = { mode: 'rolling', live: true, state: 'idle', waiting: 0, holder: null, cleanup: null, revision: 1 } as const
  const probe = { available: true, runner: false, tools: [], detail: 'Check the runner.' }
  const target = { ...registration(), box, observation: probe, has_runner: false } as Environment
  assert.equal(needsSharedRunner(target), false)
  assert.ok(needsSharedRunner({ ...target, platform: 'macos', observation: null }))
  const managed = { ...target, box: { ...box, mode: 'snapshots' as const }, observation: { ...probe, available: false } }
  assert.ok(needsSharedRunner({ ...managed, box: { ...managed.box, power: 'off' } }))
  assert.equal(needsSharedRunner({ ...managed, box: { ...managed.box, power: 'running' } }), false)
  assert.equal(needsSharedRunner({ ...managed, box: { ...managed.box, power: 'off', state: 'needs_look' } }), false)
  assert.equal(needsSharedRunner({ ...target, has_runner: true, observation: null }), false)
  assert.equal(needsSharedRunner({ ...target, observation: { ...probe, can_prepare: false } }), false)
  assert.equal(needsSharedRunner({ ...target, observation: { ...probe, runner: true } }), false)
  const allowed = { ...target, observation: { ...probe, can_prepare: true } }
  assert.ok(needsSharedRunner(allowed))
  const repair = { ...allowed, has_runner: true, observation: { ...allowed.observation, runner: true } }
  assert.ok(needsSharedRunner(repair))
  assert.equal(needsSharedRunner({ ...repair, platform: 'macos' }), false)
  assert.equal(needsSharedRunner({ ...repair, box: undefined }), false)
  assert.equal(needsSharedRunner({ ...repair, box: { ...box, live: false } }), false)
  assert.equal(needsSharedRunner({ ...allowed, box: { ...box, live: false } }), false)
  assert.equal(needsSharedRunner({ ...allowed, box: undefined }), false)
  assert.equal(needsSharedRunner({ ...allowed, platform: 'windows' }), false)
})
