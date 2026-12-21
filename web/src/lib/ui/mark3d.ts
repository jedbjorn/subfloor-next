// The three-slab mark as real geometry, for the reveal and for sizes from 48 px up.
//
// Orthographic camera, turntable rotation (yaw about the vertical axis, pitch = elevation).
// Three glass slabs, each a convex box, stacked on the vertical axis. Because the slabs are
// separated by horizontal planes, exact occlusion is: slabs in order along the vertical axis as
// seen by the camera, and within a slab, faces turned away from the camera first.
//
// Grid (standard view: yaw 45, pitch 30, a 2:1 projection), module 4 units: a slab is 48 x 24 on
// screen, its edge 4, the air between slabs 8, the pitch 12.
// One light, fixed to the camera: from the upper left, in front of the picture plane. The warm
// source sits under the stack: the lowest slab carries it on its edge and underside, the slabs
// above only on their lower arris.
//
// A slab can be moved as a body: scaled (sx, sy, st), leaned (lr, ln: degrees toward screen right
// and toward the viewer), turned (rot), shifted (dx, dy), lifted (z). The reveal uses this.

const DEG = Math.PI / 180
const COS30 = Math.cos(30 * DEG)

export const GRID = {
  side: 24 * Math.SQRT2, // side of the square slab
  thick: 4 / COS30, // 4 on screen at pitch 30
  pitch: 12 / COS30, // 12 on screen at pitch 30
}

type RGB = [number, number, number]
type Point = [number, number, number]

export type Slab = {
  z: number; half: number; t: number; dx: number; dy: number; rot: number; alpha: number; glow: number
  sx: number; sy: number; st: number; lr: number; ln: number
}

type SlabPaint = { face: string; face2: string; rim: string; rimLo: string; under: string; warm: number }
type Palette = {
  slabs: SlabPaint[]; lo: string; hi: string; warmLo: string; warmHi: string; line: string; sunset: string
  faceAlpha: [number, number][]; glint: number; rimAlpha: number[]; backAlpha: number; lineAlpha: number
  backLine: number; edge?: string; edgeAlpha?: number
}

// `dark` is for near-black surfaces, `light` for white and paper. Slabs from the lit one up.
export const palettes: Record<'dark' | 'light', Palette> = {
  dark: {
    slabs: [
      { face: '#3b78e2', face2: '#2f69d8', rim: '#f47b37', rimLo: '#ff9a52', under: '#f47b37', warm: 1 },
      { face: '#7db2ff', face2: '#5e9cfa', rim: '#74acff', rimLo: '#5c97f5', under: '#f47b37', warm: 1 },
      { face: '#c6ddff', face2: '#8fbfff', rim: '#a9ceff', rimLo: '#7fb0fb', under: '#f47b37', warm: 0 },
    ],
    lo: '#1a4cb4', hi: '#f2f7ff', warmLo: '#5a1f06', warmHi: '#ffc793', line: '#ffffff', sunset: '#f47b37',
    faceAlpha: [[0.97, 0.92], [0.96, 0.84], [0.97, 0.86]], glint: 0.2,
    rimAlpha: [0.98, 0.94, 0.88], backAlpha: 0.04, lineAlpha: 0.66, backLine: 0.3,
  },
  light: {
    slabs: [
      { face: '#2a63cf', face2: '#1f56c2', rim: '#e56420', rimLo: '#f58a3c', under: '#e56420', warm: 1 },
      { face: '#4c8af0', face2: '#3172e2', rim: '#2f6fde', rimLo: '#2259c4', under: '#e56420', warm: 1 },
      { face: '#8fbcff', face2: '#5d98f4', rim: '#5b97f2', rimLo: '#3f7fe4', under: '#e56420', warm: 0 },
    ],
    lo: '#0b1f52', hi: '#ffffff', warmLo: '#6b2406', warmHi: '#ffbf8a', line: '#ffffff', sunset: '#e56420',
    faceAlpha: [[0.97, 0.9], [0.94, 0.72], [0.9, 0.52]], glint: 0.22,
    rimAlpha: [0.98, 0.96, 0.94], backAlpha: 0.05, lineAlpha: 0.86, backLine: 0.34,
    // On white the silhouette cannot be a white line: the far edges of a top face take a deep blue hairline.
    edge: '#123a8c', edgeAlpha: 0.3,
  },
}

function hex(c: string): RGB {
  return [parseInt(c.slice(1, 3), 16), parseInt(c.slice(3, 5), 16), parseInt(c.slice(5, 7), 16)]
}
function toHex(rgb: RGB) {
  return '#' + rgb.map(v => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('')
}
function mix(a: RGB, b: RGB, t: number): RGB {
  return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
// k = 1 keeps the colour, k < 1 moves toward `lo`, k > 1 toward `hi`.
function shade(c: RGB, k: number, lo: RGB, hi: RGB) {
  return k >= 1 ? mix(c, hi, Math.min(1, k - 1)) : mix(c, lo, Math.min(1, 1 - k))
}
function norm(v: Point): Point {
  const l = Math.hypot(v[0], v[1], v[2])
  return [v[0] / l, v[1] / l, v[2] / l]
}
// View space: x right, y up, z toward the viewer.
const LIGHT = norm([-0.5, 0.75, 0.45])
const HALF = norm([LIGHT[0], LIGHT[1], LIGHT[2] + 1])

export function restingSlabs(): Slab[] {
  return [0, 1, 2].map(i => ({
    z: (i - 1) * GRID.pitch, half: GRID.side / 2, t: GRID.thick, dx: 0, dy: 0, rot: 0, alpha: 1, glow: 1,
    sx: 1, sy: 1, st: 1, lr: 0, ln: 0,
  }))
}

function camera(yawDeg: number, pitchDeg: number) {
  const cy = Math.cos(yawDeg * DEG), sy = Math.sin(yawDeg * DEG)
  const cp = Math.cos(pitchDeg * DEG), sp = Math.sin(pitchDeg * DEG)
  return {
    // world point -> [screen x, screen y (down), depth toward the viewer]
    project(x: number, y: number, z: number): Point {
      const x1 = x * cy - y * sy, y1 = x * sy + y * cy
      return [x1, -z * cp + y1 * sp, y1 * cp + z * sp]
    },
    // world normal -> view-space normal
    normal(nx: number, ny: number, nz: number): Point {
      const x1 = nx * cy - ny * sy, y1 = nx * sy + ny * cy
      return [x1, nz * cp - y1 * sp, y1 * cp + nz * sp]
    },
    above: sp >= 0,
    right: [cy, -sy] as const, // world direction of screen right
    near: [sy, cy] as const, // world direction toward the viewer
  }
}

type Face = {
  kind: 'top' | 'under' | 'side'; front: boolean; points: Point[]; alpha: number
  fill: string; fill2?: string; fillAlpha: number; fa1?: number; fa2?: number; sheen?: boolean
  glint?: [number, number][]; glintAlpha?: number
  stroke: string; strokeAlpha: number
  arris?: [Point, Point]; arrisColor?: string; arrisAlpha?: number; arrisW?: number
}

export type MarkView = { yaw?: number; pitch?: number; slabs?: Slab[]; palette?: 'dark' | 'light'; stroke?: number; id?: string }

/** The faces to paint, in paint order. */
function faces(view: MarkView): Face[] {
  const pal = palettes[view.palette ?? 'dark']
  const slabs = view.slabs ?? restingSlabs()
  const cam = camera(view.yaw ?? 45, view.pitch ?? 30)
  const lo = hex(pal.lo), hi = hex(pal.hi), warmLo = hex(pal.warmLo), warmHi = hex(pal.warmHi)
  const out: Face[] = []
  const order = slabs.map((_, i) => i).sort((a, b) => cam.above ? slabs[a].z - slabs[b].z : slabs[b].z - slabs[a].z)

  for (const i of order) {
    const s = slabs[i], m = pal.slabs[Math.min(i, pal.slabs.length - 1)]
    if (s.alpha <= 0.001) continue
    const glow = s.glow
    const hx = s.half * s.sx, hy = s.half * s.sy, ht = s.t * s.st / 2
    const cr = Math.cos(s.rot * DEG), sr = Math.sin(s.rot * DEG)
    // lean: rotate about a horizontal axis so the side toward `u` goes down
    const lean = (v: Point, u: readonly [number, number], deg: number): Point => {
      if (!deg) return v
      const c = Math.cos(deg * DEG), sn = Math.sin(deg * DEG), kx = -u[1], ky = u[0]
      const kv = kx * v[0] + ky * v[1]
      return [v[0] * c + ky * v[2] * sn + kx * kv * (1 - c),
        v[1] * c - kx * v[2] * sn + ky * kv * (1 - c),
        v[2] * c + (kx * v[1] - ky * v[0]) * sn]
    }
    const turn = (x: number, y: number, z: number) =>
      lean(lean([x * cr - y * sr, x * sr + y * cr, z], cam.near, s.ln), cam.right, s.lr)
    const place = (x: number, y: number, z: number) => {
      const v = turn(x, y, z)
      return cam.project(v[0] + s.dx, v[1] + s.dy, v[2] + s.z)
    }
    const nrm = (x: number, y: number, z: number) => { const v = turn(x, y, z); return cam.normal(v[0], v[1], v[2]) }
    const sq = [[-1, -1], [1, -1], [1, 1], [-1, 1]]
    const top = sq.map(c => place(c[0] * hx, c[1] * hy, ht))
    const bot = sq.map(c => place(c[0] * hx, c[1] * hy, -ht))
    const sideN = [[0, -1], [1, 0], [0, 1], [-1, 0]]
    const list: { kind: Face['kind']; n: Point; p: Point[] }[] = [
      { kind: 'top', n: nrm(0, 0, 1), p: top },
      { kind: 'under', n: nrm(0, 0, -1), p: bot.slice().reverse() },
    ]
    for (let k = 0; k < 4; k++) {
      const k2 = (k + 1) % 4
      list.push({ kind: 'side', n: nrm(sideN[k][0], sideN[k][1], 0), p: [top[k], top[k2], bot[k2], bot[k]] })
    }
    list.sort((f, g) => f.n[2] - g.n[2]) // faces turned away first

    for (const f of list) {
      if (Math.abs(f.n[2]) <= 1e-6) continue // edge-on
      const front = f.n[2] > 1e-6
      const lam = Math.max(0, f.n[0] * LIGHT[0] + f.n[1] * LIGHT[1] + f.n[2] * LIGHT[2])
      const sp = Math.pow(Math.max(0, f.n[0] * HALF[0] + f.n[1] * HALF[1] + f.n[2] * HALF[2]), 26)
      const warm = m.warm * glow
      const line = { stroke: pal.line, strokeAlpha: front ? pal.lineAlpha : pal.lineAlpha * pal.backLine }
      if (f.kind === 'top') {
        // A face is clear where you look down through it and reflective toward its far edge.
        const kt = 0.94 + 0.08 * lam + 0.5 * sp
        const fa = pal.faceAlpha[i]
        const item: Face = {
          kind: 'top', front, points: f.p, alpha: s.alpha, sheen: front, fillAlpha: 1,
          fill: toHex(shade(hex(m.face), kt, lo, hi)), // far edge: reflects the room
          fill2: toHex(shade(hex(m.face2), kt, lo, hi)), // near edge: you see through it
          fa1: front ? fa[0] : pal.backAlpha,
          fa2: front ? Math.min(1, fa[1] + 0.2 * sp) : pal.backAlpha,
          stroke: front && pal.edge ? pal.edge : pal.line,
          strokeAlpha: front ? (pal.edge ? pal.edgeAlpha! : pal.lineAlpha) : pal.lineAlpha * pal.backLine,
        }
        if (front && pal.glint) {
          // the room's light, reflected: a band parallel to the lit far edge, widest on the floor slab
          const q = f.p, e = q.map(p => p[0] + p[1] * 0.6)
          const j0 = e.indexOf(Math.min(...e)) // the corner nearest the light
          const A = q[j0], B = q[(j0 + 1) % 4], C = q[(j0 + 2) % 4], D = q[(j0 + 3) % 4]
          const lerp = (P: Point, Q: Point, t: number): [number, number] => [P[0] + (Q[0] - P[0]) * t, P[1] + (Q[1] - P[1]) * t]
          item.glint = [lerp(A, D, 0.14), lerp(B, C, 0.14), lerp(B, C, 0.3), lerp(A, D, 0.3)]
          item.glintAlpha = pal.glint * [0.35, 0.6, 1][i]
        }
        out.push(item)
      } else if (f.kind === 'under') {
        // Only the lowest slab is the lamp. The slabs above keep their blue and are simply
        // brighter underneath, where the light reaches them.
        const lamp = i === 0 ? Math.min(1, glow) : 0
        const cu = mix(shade(hex(m.face), 1.12, lo, hi), hex(m.under), lamp)
        out.push({
          kind: 'under', front, points: f.p, alpha: s.alpha, ...line,
          fill: toHex(shade(cu, 1 + 0.25 * sp, warmLo, i === 0 ? warmHi : hi)),
          fillAlpha: front ? 0.9 + 0.06 * lamp : 0,
        })
      } else {
        // The edge of the glass: dense, takes the key light. The lowest slab is edge-lit warm.
        const isWarm = i === 0
        const k1 = 0.66 + 0.6 * lam + 0.6 * sp
        let base = hex(m.rim), baseLo = hex(m.rimLo)
        if (isWarm) {
          // glow fades the warm edge back to the slab's own blue
          base = mix(hex(m.face), base, Math.min(1, glow))
          baseLo = mix(hex(m.face), baseLo, Math.min(1, glow))
        }
        // a lit warm edge goes to a lighter orange, never to white
        const cTop = shade(base, k1, isWarm ? warmLo : lo, isWarm ? mix(warmHi, base, 1 - Math.min(1, glow)) : hi)
        const cBot = shade(baseLo, k1 + (isWarm ? 0.12 : 0), isWarm ? warmLo : lo, isWarm ? mix(warmHi, baseLo, 1 - Math.min(1, glow)) : hi)
        out.push({
          kind: 'side', front, points: f.p, alpha: s.alpha,
          fill: toHex(cTop), fill2: toHex(cBot),
          fillAlpha: front ? pal.rimAlpha[i] : pal.backAlpha,
          stroke: pal.line, strokeAlpha: front ? pal.lineAlpha * 0.8 : pal.lineAlpha * pal.backLine,
          // the lower arris picks up the warm source
          arris: [f.p[3], f.p[2]], arrisColor: pal.sunset,
          arrisAlpha: (front ? 1 : 0.3) * Math.min(1, warm) * (isWarm ? 0 : 1),
          arrisW: 1 + 0.9 * Math.max(0, warm - 1),
        })
      }
    }
  }
  return out
}

const r2 = (v: number) => Math.round(v * 100) / 100
const pts = (p: readonly (readonly number[])[]) => p.map(q => r2(q[0]) + ',' + r2(q[1])).join(' ')

/** SVG markup for the mark (inner content, no <svg> wrapper), centred on the origin, 72 units square. */
export function markMarkup(view: MarkView = {}) {
  const sw = view.stroke ?? 0.5
  const id = 'sfm' + (view.id ?? '')
  let defs = '', body = ''
  faces(view).forEach((f, n) => {
    const p = f.points
    let fill = f.fill, fillAlpha = f.fillAlpha
    let gx1 = 0, gy1 = 0, gx2 = 0, gy2 = 0, grad = false
    if (f.kind === 'side' && f.fill2 && f.fill2 !== f.fill) {
      gx1 = (p[0][0] + p[1][0]) / 2; gy1 = (p[0][1] + p[1][1]) / 2
      gx2 = (p[3][0] + p[2][0]) / 2; gy2 = (p[3][1] + p[2][1]) / 2
      grad = true
    } else if (f.kind === 'top' && f.sheen && f.fill2 !== f.fill) {
      const ys = p.map(q => q[1])
      gy1 = Math.min(...ys); gy2 = Math.max(...ys)
      grad = true
    }
    const top = f.kind === 'top'
    if (grad && Math.abs(gx1 - gx2) + Math.abs(gy1 - gy2) > 0.01) {
      const stop = (at: number, colour: string, alpha: number | undefined) =>
        `<stop offset="${at}" stop-color="${colour}"${top && alpha! < 1 ? ` stop-opacity="${r2(alpha!)}"` : ''}/>`
      defs += `<linearGradient id="${id}g${n}" gradientUnits="userSpaceOnUse" x1="${r2(gx1)}" y1="${r2(gy1)}" x2="${r2(gx2)}" y2="${r2(gy2)}">` +
        stop(0, f.fill, f.fa1) + stop(1, f.fill2!, f.fa2) + '</linearGradient>'
      fill = `url(#${id}g${n})`
    } else if (top && f.fill2) {
      fill = f.fill2
      fillAlpha = f.fa2!
    }
    const fa = r2(fillAlpha * f.alpha), sa = r2(f.strokeAlpha * f.alpha)
    body += `<polygon points="${pts(p)}" fill="${fill}"${fa < 1 ? ` fill-opacity="${fa}"` : ''}` +
      (sw <= 0 ? '' : ` stroke="${f.stroke}" stroke-opacity="${sa}" stroke-width="${sw}" stroke-linejoin="round"`) + '/>'
    if (f.glint) {
      const g = f.glint, gid = id + 'r' + n
      defs += `<linearGradient id="${gid}" gradientUnits="userSpaceOnUse" x1="${r2(g[0][0])}" y1="${r2(g[0][1])}" x2="${r2(g[1][0])}" y2="${r2(g[1][1])}">` +
        `<stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset="0.35" stop-color="#fff" stop-opacity="${r2(f.glintAlpha!)}"/>` +
        '<stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>'
      body += `<polygon points="${pts(g)}" fill="url(#${gid})"${f.alpha < 1 ? ` fill-opacity="${r2(f.alpha)}"` : ''}/>`
    }
    if (f.arris && f.arrisAlpha! > 0.01) {
      body += `<line x1="${r2(f.arris[0][0])}" y1="${r2(f.arris[0][1])}" x2="${r2(f.arris[1][0])}" y2="${r2(f.arris[1][1])}"` +
        ` stroke="${f.arrisColor}" stroke-opacity="${r2(f.arrisAlpha! * f.alpha)}" stroke-width="${r2(sw * 1.1 * (f.arrisW ?? 1))}" stroke-linecap="round"/>`
    }
  })
  return (defs ? '<defs>' + defs + '</defs>' : '') + body
}
