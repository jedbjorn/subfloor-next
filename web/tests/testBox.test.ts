import { test } from 'node:test'
import assert from 'node:assert/strict'
import { boxImages, boxState, forDev, lookWords, powerWords, type Machine, type TestBox } from '../src/environments.ts'

const now = 1_800_000_000_000
const box: TestBox = {
  mode: 'snapshots', state: 'idle', holder: null, waiting: 0, cleanup: null, look: null, revision: 1,
  power: 'off', images: [{ kind: 'fresh', gen: 1, since: now / 1000 - 3 * 3600 }],
}
const machine = (extra: Partial<Machine> & Record<string, unknown> = {}) => ({
  id: 'm', name: 'Test box', kind: 'tailscale', platform: 'linux', address: 'box1.example.ts.net', revision: 1,
  paused: false, pause_note: '', checked_at: null, observation: null, box, ...extra,
}) as Machine

test('a snapshot box shows its image age and power in fixed words', () => {
  assert.equal(boxImages(box, now), 'Fresh 3 h')
  assert.equal(boxImages({ ...box, images: [{ kind: 'fresh', gen: 1, since: null }] }, now), '')
  const ready = { kind: 'ready' as const, gen: 2, since: now / 1000 - 3 * 86400 }
  assert.equal(boxImages({ ...box, images: [...box.images!, { ...ready, project: 'Shop' }] }, now), 'Fresh 3 h · Ready Shop 3 d')
  assert.equal(boxImages({ ...box, images: [...box.images!, ready] }, now), 'Fresh 3 h · Ready 3 d')
  assert.equal(powerWords[box.power!], 'Off')
  assert.equal(powerWords.unknown, 'Power unknown')
  assert.equal(boxState(box), 'Idle')
  assert.equal(lookWords.unknown, 'The host could not confirm the last reset.')
})

test('dev hints show on a test box only when it is also used for dev', () => {
  assert.equal(forDev(machine()), false)
  assert.equal(forDev(machine({ box: undefined })), true)
  assert.equal(forDev(machine({ runner: 'paired' })), true)
  assert.equal(forDev(machine({ active: true })), true)
  assert.equal(forDev(machine({ selected: 1 })), true)
  assert.equal(forDev(machine({ observation: { available: true, runner: true, tools: [], detail: '' } })), true)
})

test('a box DevOps cleans says so and waits for no one', () => {
  const look = { reason: 'changes' as const }
  assert.equal(boxState({ ...box, state: 'needs_look', look, devops: true }), 'DevOps is cleaning it')
  assert.equal(boxState({ ...box, state: 'needs_look', look }), 'Needs a look')
})
