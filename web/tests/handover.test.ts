import assert from 'node:assert/strict'
import test from 'node:test'
import { handover, HANDOVER } from '../src/lib/ui/handover.ts'
import { restingSlabs } from '../src/lib/ui/mark3d.ts'

const at = (t: number) => {
  const slabs = restingSlabs()
  return { slabs, scene: handover(slabs, t) }
}

test('the lit slab comes in along the datum and the stack ends at rest', () => {
  const start = at(0), end = at(HANDOVER)
  assert.ok(start.scene.x < -24 && start.slabs[0].alpha === 0)
  for (const [i, slab] of end.slabs.entries())
    for (const [key, value] of Object.entries(restingSlabs()[i]))
      assert.ok(Math.abs(slab[key as keyof typeof slab] - value) < 1e-9, `${i} ${key}`)
  assert.deepEqual(end.scene, { datum: 1, written: 1, ink: 0, x: -0 })
})

test('it never passes under a slab that is still too low', () => {
  for (let t = 0; t <= HANDOVER; t += 0.02) {
    const { slabs } = at(t)
    assert.ok(slabs[1].z - slabs[0].z >= restingSlabs()[1].z - restingSlabs()[0].z - 1e-9)
  }
})
