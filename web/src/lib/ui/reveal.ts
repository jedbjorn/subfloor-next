// The reveal: the datum line draws, the lit slab rises, the subfloor comes down and settles. The
// floor slab comes down last and lands out of register. It notices, gathers itself, hops and puts
// itself right. Only then does the light come up through the stack, and the name arrives.
//
// The floor slab is animated as a body: it stretches as it falls and squashes when it lands (volume
// kept), it holds a beat before it acts, it crouches before it moves, it goes past square and comes
// back, and the slabs under it give a little when it lands. The character is only in the timing.
import { GRID, type Slab } from './mark3d.ts'

const clamp01 = (t: number) => t < 0 ? 0 : t > 1 ? 1 : t
export const span = (t: number, a: number, b: number) => clamp01((t - a) / (b - a))
export const outCubic = (t: number) => 1 - Math.pow(1 - t, 3)
export const outQuint = (t: number) => 1 - Math.pow(1 - t, 5)

const eases = {
  lin: (t: number) => t,
  out: outCubic,
  io: (t: number) => t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2,
  out2: (t: number) => 1 - (1 - t) * (1 - t),
  in2: (t: number) => t * t,
}
/** [time, value, ease into this key]. Before the first key: its value. After the last: its value. */
type Key = [number, number, (keyof typeof eases)?]
function track(keys: Key[], t: number) {
  if (t <= keys[0][0]) return keys[0][1]
  for (let i = 1; i < keys.length; i++) {
    if (t <= keys[i][0]) {
      const a = keys[i - 1], b = keys[i]
      return a[1] + (b[1] - a[1]) * eases[b[2] ?? 'io']((t - a[0]) / (b[0] - a[0]))
    }
  }
  return keys[keys.length - 1][1]
}

/** How long the floor slab is in the air before it lands. */
const FALL = 0.62
/** When the floor slab touches down, seconds into the arrival. */
export const LAND = 1.42

// The hop. Times are seconds after the floor slab touches down.
const hop = {
  dur: 1.75, light: 1.38, give: 0.1,
  z: [[-FALL, 26], [0, 0, 'in2'], [0.9, 0], [1.06, 7.5, 'out2'], [1.24, 0, 'in2']] as Key[],
  st: [[-FALL, 1.26], [-0.06, 1.32], [0.07, 0.6, 'out'], [0.21, 1.14], [0.34, 1], [0.72, 1], [0.9, 0.66],
    [0.98, 1.36, 'out'], [1.12, 1.12], [1.22, 1.2], [1.3, 0.62, 'out'], [1.45, 1.1], [1.58, 1]] as Key[],
  rot: [[-FALL, 22], [0, 13, 'lin'], [0.5, 13], [0.57, 15.4], [0.64, 11.2], [0.71, 13.6], [0.9, 16.5],
    [1.24, -3.6], [1.4, 1.3], [1.54, -0.4], [1.66, 0]] as Key[],
  dx: [[-FALL, 5.6], [0, 4.8, 'lin'], [0.72, 4.8], [0.9, 5.6], [1.24, -0.6], [1.42, 0.15], [1.6, 0]] as Key[],
  dy: [[-FALL, -1.8], [0, -1.5, 'lin'], [0.9, -1.5], [1.24, 0.2], [1.42, 0]] as Key[],
  // the look: it tips toward the stack it missed
  lr: [[0.26, 0], [0.38, -6, 'out'], [0.56, -6], [0.74, 0]] as Key[],
  ln: [[0.26, 0], [0.38, 3, 'out'], [0.56, 3], [0.74, 0]] as Key[],
}

/** When the stack is square and lit. */
export const END = LAND + hop.dur
/** The name has arrived and the lockup rests. */
export const TOTAL = END + 0.9

/** Put the three slabs where they are at second t. Returns the turn into the standard view (0..1)
 *  and the light coming up (0..1). */
export function arrive(slabs: Slab[], t: number) {
  const u = t - LAND, th = GRID.thick
  // slab 0: the lit one, rises to the datum
  const rise = -GRID.pitch - 7 * (1 - outCubic(span(t, 0.12, 0.72)))
  slabs[0].alpha = outCubic(span(t, 0.12, 0.5))
  // slab 1: comes down, squashes a little, settles
  const a1 = span(t, 0.48, 1.0)
  let s1 = track([[0.48, 1.12], [0.98, 1.16], [1.08, 0.78, 'out'], [1.22, 1.06], [1.34, 1]], t)
  slabs[1].alpha = outCubic(span(t, 0.48, 0.8))
  // slab 2: the performance
  const top = slabs[2]
  top.alpha = outCubic(span(u, -FALL, -FALL + 0.3))
  top.rot = track(hop.rot, u); top.dx = track(hop.dx, u); top.dy = track(hop.dy, u)
  top.lr = track(hop.lr, u); top.ln = track(hop.ln, u)
  // the slabs underneath give when the floor slab lands from its hop, the nearer one more
  const hit = hop.z[hop.z.length - 1][0]
  const give = (delay: number, k: number) =>
    1 - hop.give * k * track([[0, 0], [0.09, 1, 'out'], [0.24, -0.35], [0.36, 0]], u - hit - delay)
  s1 *= give(0.02, 1)
  // squash and stretch keep the volume, and a slab is squashed onto its underside, not its middle
  const body = (s: Slab, home: number, lift: number, k: number) => {
    const w = Math.pow(k, -0.42)
    s.st = k; s.sx = w; s.sy = w; s.z = home + lift + (k - 1) * th / 2
  }
  body(slabs[0], rise, 0, give(0.07, 0.5))
  body(slabs[1], 0, 20 * (1 - eases.in2(a1)), s1)
  body(top, GRID.pitch, track(hop.z, u), track(hop.st, u))
  // the light: the lit slab glows from the start, the rest comes up only when the stack is square
  const lit = span(u, hop.light, hop.light + 0.5)
  const flare = track([[0, 0], [0.14, 1, 'out'], [0.5, 0, 'io']], u - hop.light)
  slabs[0].glow = outCubic(span(t, 0.3, 1.0))
  slabs[1].glow = outCubic(span(lit, 0, 0.5)) * (1 + 0.7 * flare)
  top.glow = 1
  return { cam: outQuint(span(t, 0.1, 1.5)), pulse: flare }
}

/** Once per browser session, never for an automated browser, always when asked for by address. */
export function revealDue(state: { seen: boolean; automated: boolean; asked: boolean }) {
  return state.asked || (!state.seen && !state.automated)
}
