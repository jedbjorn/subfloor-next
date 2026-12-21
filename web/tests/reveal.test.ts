import assert from 'node:assert/strict'
import test from 'node:test'
import { clockOffset, clockSpan } from '../src/lib/ui/mark.ts'
import { markMarkup, restingSlabs } from '../src/lib/ui/mark3d.ts'
import { arrive, END, LAND, revealDue, TOTAL } from '../src/lib/ui/reveal.ts'

const at = (t: number) => {
  const slabs = restingSlabs()
  return { slabs, ...arrive(slabs, t) }
}

test('the floor slab lands off, notices and hops square', () => {
  const landed = at(LAND).slabs[2]
  assert.equal(landed.rot, 13)
  assert(landed.dx! > 4, 'out of register')
  // It holds a beat before it acts.
  assert.equal(at(LAND + 0.4).slabs[2].rot, 13)
  // The hop takes it off the stack and past square before it settles.
  const rest = at(END).slabs[2]
  assert(at(LAND + 1.06).slabs[2].z! > rest.z! + 5, 'in the air')
  assert(at(LAND + 1.24).slabs[2].rot! < 0, 'past square')
  assert.deepEqual([rest.rot, rest.dx, rest.dy, rest.st], [0, 0, 0, 1])
})

test('the reveal ends on the resting mark', () => {
  const end = at(TOTAL)
  assert.equal(end.cam, 1)
  assert.equal(end.pulse, 0)
  for (const palette of ['dark', 'light'] as const) {
    assert.equal(markMarkup({ slabs: end.slabs, palette, id: 'a' }), markMarkup({ slabs: restingSlabs(), palette, id: 'a' }))
  }
  // The light comes up only once the stack is square.
  assert.equal(at(LAND + 1).slabs[1].glow, 0)
  assert.equal(at(END).slabs[1].glow! >= 1, true)
  assert(TOTAL > END && TOTAL < 4.5)
})

test('the reveal plays once per session, never for an automated browser, always when asked', () => {
  assert.equal(revealDue({ seen: false, automated: false, asked: false }), true)
  assert.equal(revealDue({ seen: true, automated: false, asked: false }), false)
  assert.equal(revealDue({ seen: false, automated: true, asked: false }), false)
  assert.equal(revealDue({ seen: true, automated: true, asked: true }), true)
})

test('working marks share one clock', () => {
  assert.equal(clockOffset(0), '0.000s')
  assert.equal(clockOffset(2500), '-2.500s')
  assert.equal(clockOffset(clockSpan * 1000 + 2500), '-2.500s')
  // Whole turns of both loops fit the span, so a mark that joins late is in step with the rest.
  for (const loop of [2.4, 1.8]) assert.equal(Math.round(clockSpan / loop * 1e6) % 1e6, 0)
})
