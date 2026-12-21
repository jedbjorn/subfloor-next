import { test } from 'node:test'
import assert from 'node:assert/strict'
import { kinds, registration, requirements, type MachineRequest } from '../src/environments.ts'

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
