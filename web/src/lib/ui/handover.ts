// A new chat opens: the last one hands over. An ink stroke is written on the lit slab, which then
// comes in along the datum and slides under the two that wait for it. They come down on it, and the
// light goes up through the stack. About two seconds, calm: one movement at a time, nothing bounces.
import { GRID, type Slab } from './mark3d.ts'
import { outCubic, span } from './reveal.ts'

/** The stack is square, lit and at rest. */
export const HANDOVER = 2

const inOut = (t: number) => t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2
/** How far left of the stack the lit slab starts, in mark units (72 to the mark). */
const AWAY = 33
/** How high the two blue slabs wait. */
const LIFT = 5

/** Put the three slabs where they are at second t. Returns the datum drawn so far, how much of the
 *  ink is written, how strong it is and where it is: on the lit slab, `x` units right of the stack. */
export function handover(slabs: Slab[], t: number) {
  const come = inOut(span(t, 0.55, 1.4))
  const down = inOut(span(t, 1.3, 1.75))
  const lit = slabs[0], x = -AWAY * (1 - come)
  // Screen right in the standard view (yaw 45), so the slab keeps to the datum.
  lit.dx = x * Math.SQRT1_2
  lit.dy = -x * Math.SQRT1_2
  lit.alpha = outCubic(span(t, 0, 0.35))
  for (const slab of slabs.slice(1)) {
    slab.z += LIFT * (1 - down)
    slab.alpha = 0.55 + 0.45 * down
  }
  // The light reaches the slabs above once they are down.
  slabs[1].glow = outCubic(span(t, 1.6, HANDOVER))
  return { datum: outCubic(span(t, 0, 0.7)), written: inOut(span(t, 0.2, 0.62)), ink: 1 - span(t, 0.95, 1.2), x }
}

/** Where the ink is on a slab at rest at the datum: two lines along its face, in mark units. */
export const inkLines = [
  { x1: -9, y1: 0, x2: 3, y2: 6 },
  { x1: -3, y1: -1, x2: 5, y2: 3 },
].map(line => ({ ...line, y1: line.y1 + GRID.pitch * 0.866 - 2, y2: line.y2 + GRID.pitch * 0.866 - 2 }))
