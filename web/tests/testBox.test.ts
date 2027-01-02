import { test } from 'node:test'
import assert from 'node:assert/strict'
import { boxImages, boxState, forDev, lookWords, powerWords, sleepNote, type Machine, type TestBox } from '../src/environments.ts'
import { boxStatus } from '../src/statusMap.ts'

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
  assert.equal(boxState(box), 'Off, starts when needed')
  assert.equal(boxState({ ...box, power: 'running' }), 'Idle')
  assert.equal(lookWords.unknown, 'The host could not confirm the last reset.')
})

test('dev hints show on a test box only when it is also used for dev', () => {
  assert.equal(forDev(machine()), false)
  assert.equal(forDev(machine({ box: undefined })), true)
  assert.equal(forDev(machine({ runner: 'paired' })), true)
  assert.equal(forDev(machine({ active: true })), true)
  assert.equal(forDev(machine({ active: false })), true)
  assert.equal(forDev(machine({ selected: 1 })), true)
  assert.equal(forDev(machine({ observation: { available: true, runner: true, tools: [], detail: '' } })), true)
})

test('only a running legacy cleanup shows active cleanup', () => {
  const look = { reason: 'changes' as const }
  const pending = { ...box, state: 'needs_look' as const, look, devops: true }
  assert.equal(boxState(pending), 'Cleanup pending')
  for (const [cleanup_status, label, icon] of [
    ['queued', 'Cleanup queued', 'waiting'], ['blocked', 'Cleanup waiting to retry', 'waiting'],
    ['running', 'Cleanup running', 'working'],
  ] as const) {
    const guest = { ...pending, cleanup_status }
    assert.equal(boxState(guest), label)
    assert.equal(boxStatus(guest), icon)
  }
  assert.equal(boxState({ ...box, state: 'needs_look', look }), 'Needs a look')
})

test('a sleeping box shows its last seen time in the viewer local time', () => {
  const last_seen = Math.floor(Date.now() / 1000) - 60
  const local = new Date(last_seen * 1000).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  const note = sleepNote({ ...box, sleep_note: 'Asleep or off, last seen 23:17 CET. Wake it at the machine or turn it on.', last_seen, sleep_linked: false })
  assert.ok(note.includes(local), note)
  assert.ok(note.includes('Wake it at the machine'), note)
  assert.ok(sleepNote({ ...box, sleep_note: '...', last_seen, sleep_linked: true }).includes('powered-off VM'))
  assert.equal(sleepNote({ ...box, sleep_note: 'unchanged' }), 'unchanged')
})

test('a live tag is distinct from reachability and stale box state', () => {
  assert.equal(boxState({ ...box, live: false }), 'Test tag not verified')
  assert.equal(boxState({ ...box, live: true, state: 'offline' }), 'Offline')
})

test('preparation and a concrete setup failure are distinct from leftover files', () => {
  for (const reason of ['setup', 'capability', 'access'] as const) {
    const guest = { ...box, state: 'needs_look' as const, look: { reason } }
    assert.equal(boxState({ ...guest, devops: true }), 'Preparing test box')
    assert.equal(boxState(guest), 'Setup needs attention')
    assert.ok(lookWords[reason])
    assert.equal(boxState({ ...guest, live: false }), 'Test tag not verified')
  }
})
