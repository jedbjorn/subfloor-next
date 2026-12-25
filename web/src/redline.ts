// Redlines: marks a person draws on a picture and sends to an agent. One painter for the screen and for the PNG, so
// what is seen is what is sent. Marks are kept in the picture's own pixels and stay put under zoom and scroll.

export type Kind = 'pen' | 'line' | 'arrow' | 'box' | 'circle' | 'text' | 'button' | 'dropdown' | 'card' | 'group' | 'header' | 'footer'
export type Point = { x: number; y: number }
export interface Mark { id: number; kind: Kind; color: string; at: Point[]; text: string; comment: string }
export type Rect = { x: number; y: number; w: number; h: number }
export type Size = { w: number; h: number }

export const MOST = 6, TEXT = 30, COMMENT = 50, GENERAL = 200
export const SHAPES: Kind[] = ['button', 'dropdown', 'card', 'group', 'header', 'footer']
export const NAMES: Record<Kind, string> = {
  pen: 'Pen', line: 'Line', arrow: 'Arrow', box: 'Box', circle: 'Circle', text: 'Text',
  button: 'Button', dropdown: 'Dropdown', card: 'Card', group: 'Group', header: 'Header', footer: 'Footer',
}
// Drawn into pictures, the same in both themes: not interface colors.
export const COLORS = [
  { name: 'Red', value: '#e5342f' }, { name: 'Yellow', value: '#f5b800' }, { name: 'Green', value: '#14853d' },
  { name: 'Blue', value: '#1c64e0' }, { name: 'Black', value: '#141418' },
]
const INK = '#141418', PAPER = '#ffffff', CHOSEN = '#1c64e0'

/** Takes words: a box, a circle, a shape or a piece of text. */
export const labelled = (kind: Kind) => kind === 'box' || kind === 'circle' || kind === 'text' || SHAPES.includes(kind)
const closed = (kind: Kind) => kind === 'box' || kind === 'circle' || SHAPES.includes(kind)
/** One step of a mark's size, in picture pixels: a mark reads the same on a large picture as on a small one. A long
 *  strip counts as no longer than four of its short sides, and a small picture, shown larger, takes smaller steps. */
export const unit = (picture: Size) => {
  const long = Math.min(Math.max(picture.w, picture.h), 4 * Math.min(picture.w, picture.h))
  return Math.max(Math.min(1, Math.max(.6, long / 640)), long / 1200)
}
const font = (size: number, weight = 600) => `${weight} ${size}px Inter, system-ui, sans-serif`
const clamp = (n: number, low: number, high: number) => Math.min(Math.max(n, low), Math.max(low, high))

function span(points: Point[]): Rect {
  const xs = points.map(p => p.x), ys = points.map(p => p.y)
  const x = Math.min(...xs), y = Math.min(...ys)
  return { x, y, w: Math.max(...xs) - x, h: Math.max(...ys) - y }
}
const held = (r: Rect, picture: Size): Rect => ({ ...r, x: clamp(r.x, 0, picture.w - r.w), y: clamp(r.y, 0, picture.h - r.h) })
const grown = (r: Rect, w: number, h: number): Rect => {
  const nw = Math.max(r.w, w), nh = Math.max(r.h, h)
  return { x: r.x - (nw - r.w) / 2, y: r.y - (nh - r.h) / 2, w: nw, h: nh }
}

/** A number never covers words: where it would, it moves left of them, above, below or right. */
function clear(at: Point, label: Rect, s: number, picture: Size): Point {
  // The words themselves, inside the label's padding.
  const words = { x: label.x + 5 * s, y: label.y + 4 * s, w: label.w - 10 * s, h: label.h - 8 * s }
  const off = Math.hypot(at.x - clamp(at.x, words.x, words.x + words.w), at.y - clamp(at.y, words.y, words.y + words.h))
  if (off >= 10 * s) return at
  const room = (p: Point) => p.x >= 11 * s && p.x <= picture.w - 11 * s && p.y >= 11 * s && p.y <= picture.h - 11 * s
  const mid = label.y + label.h / 2, start = clamp(label.x + 11 * s, 11 * s, picture.w - 11 * s)
  return [{ x: label.x - 11 * s, y: mid }, { x: start, y: label.y - 11 * s },
    { x: start, y: label.y + label.h + 11 * s }, { x: label.x + label.w + 11 * s, y: mid }].find(room) ?? at
}

/** `size`: of the words' letters. */
export interface Frame { rect: Rect; label?: Rect; size: number; badge: Point }
/** Where a mark is drawn. A box or a shape grows until its words fit, and stays on the picture. */
export function frame(context: CanvasRenderingContext2D, mark: Mark, picture: Size): Frame {
  const s = unit(picture)
  let letters = 16 * s
  context.font = font(letters)
  let written = mark.text ? context.measureText(mark.text).width : 0
  // The words are read in full on any picture: where they do not fit across it, they are set smaller.
  const across = Math.max(picture.w - 46 * s, picture.w / 2)
  if (written > across) {
    letters *= across / written
    context.font = font(letters)
    written = context.measureText(mark.text).width
  }
  const size = mark.text ? { w: written + 12 * s, h: letters * 1.5 } : undefined
  let rect = span(mark.at)
  let label: Rect | undefined
  const middle = (r: Rect, of: Size) => ({ x: r.x + (r.w - of.w) / 2, y: r.y + (r.h - of.h) / 2, ...of })
  if (mark.kind === 'text') {
    // Room for the words to come while there are none yet.
    label = held({ x: mark.at[0].x, y: mark.at[0].y, ...size ?? { w: 40 * s, h: 24 * s } }, picture)
    rect = label
  } else if (mark.kind === 'circle') {
    const c = { x: rect.x + rect.w / 2, y: rect.y + rect.h / 2 }
    let a = Math.max(rect.w / 2, 8 * s), b = Math.max(rect.h / 2, 8 * s)
    if (size && Math.hypot(size.w / 2 / a, size.h / 2 / b) > 1) {
      // Round the words: wider as far as the picture goes, then as much taller as that takes.
      a = Math.max(a, Math.min(size.w * .71, picture.w / 2))
      b = Math.max(b, size.h * .71)
      const taken = (size.w / 2 / a) ** 2
      if (taken + (size.h / 2 / b) ** 2 > 1) b = size.h / 2 / Math.sqrt(1 - taken)
    }
    rect = held({ x: c.x - a, y: c.y - b, w: a * 2, h: b * 2 }, picture)
    if (size) label = middle(rect, size)
  } else if (closed(mark.kind)) {
    const w = size?.w ?? 0, h = size?.h ?? 0
    const room: Record<string, [number, number]> = {
      dropdown: [w + 34 * s, h + 8 * s], card: [w + 22 * s, h * 2 + 16 * s], group: [w + 28 * s, h + 12 * s],
      header: [w + 16 * s, h + 16 * s], footer: [w + 16 * s, h + 16 * s],
    }
    const [least, tall] = room[mark.kind] ?? [w + 10 * s, h + 10 * s]
    rect = held(grown(rect, Math.max(least, 16 * s), Math.max(tall, 16 * s)), picture)
    if (size) {
      label = mark.kind === 'dropdown' ? { x: rect.x + 10 * s, y: rect.y + (rect.h - size.h) / 2, ...size }
        : mark.kind === 'card' ? { x: rect.x + 10 * s, y: rect.y + 4 * s, ...size }
        // On its top edge, as a fieldset names itself.
        : mark.kind === 'group' ? held({ x: rect.x + 16 * s, y: rect.y - size.h / 2, ...size }, picture)
        : middle(rect, size)
    }
  }
  if (label) label = held(label, picture)
  const at = mark.kind === 'pen' || mark.kind === 'line' || mark.kind === 'arrow' ? mark.at[0]
    : mark.kind === 'circle' ? { x: rect.x + rect.w * .146, y: rect.y + rect.h * .146 }
    : mark.kind === 'text' ? { x: rect.x - 11 * s, y: rect.y + rect.h / 2 }
    : { x: rect.x, y: rect.y }
  const badge = { x: clamp(at.x, 11 * s, picture.w - 11 * s), y: clamp(at.y, 11 * s, picture.h - 11 * s) }
  return { rect, label, size: letters, badge: label ? clear(badge, label, s, picture) : badge }
}

/** The card's header ends here. */
const band = (r: Rect, s: number) => r.y + Math.min(32 * s, r.h / 2)

function outline(context: CanvasRenderingContext2D, mark: Mark, r: Rect, s: number) {
  context.beginPath()
  const [from, to = from] = mark.at
  if (mark.kind === 'pen') {
    context.moveTo(from.x, from.y)
    for (const p of mark.at.slice(1)) context.lineTo(p.x, p.y)
    if (mark.at.length === 1) context.lineTo(from.x, from.y)
  } else if (mark.kind === 'line' || mark.kind === 'arrow') {
    context.moveTo(from.x, from.y)
    context.lineTo(to.x, to.y)
    if (mark.kind === 'arrow') {
      const angle = Math.atan2(to.y - from.y, to.x - from.x)
      for (const side of [-1, 1]) {
        context.moveTo(to.x, to.y)
        context.lineTo(to.x - 15 * s * Math.cos(angle + side * .5), to.y - 15 * s * Math.sin(angle + side * .5))
      }
    }
  } else if (mark.kind === 'circle') {
    context.ellipse(r.x + r.w / 2, r.y + r.h / 2, r.w / 2, r.h / 2, 0, 0, Math.PI * 2)
  } else {
    const round = mark.kind === 'button' ? Math.min(r.h / 2, r.w / 2, 18 * s) : mark.kind === 'card' || mark.kind === 'group' ? Math.min(8 * s, r.h / 4, r.w / 4) : 0
    context.roundRect(r.x, r.y, r.w, r.h, round)
    if (mark.kind === 'card') { context.moveTo(r.x, band(r, s)); context.lineTo(r.x + r.w, band(r, s)) }
    // A header closes itself off below, a footer above.
    if (mark.kind === 'header' || mark.kind === 'footer') {
      const y = mark.kind === 'header' ? r.y + r.h - Math.min(6 * s, r.h / 3) : r.y + Math.min(6 * s, r.h / 3)
      context.moveTo(r.x, y)
      context.lineTo(r.x + r.w, y)
    }
    if (mark.kind === 'dropdown') {
      const x = r.x + r.w - 14 * s, y = r.y + r.h / 2
      context.moveTo(x - 5 * s, y - 2.5 * s)
      context.lineTo(x, y + 2.5 * s)
      context.lineTo(x + 5 * s, y - 2.5 * s)
    }
  }
}

/** Draws the marks in picture pixels. `editing`: its words are in a field over it. `chosen` is on the screen only. */
export function paint(context: CanvasRenderingContext2D, marks: Mark[], picture: Size, chosen?: number, editing?: number) {
  const s = unit(picture)
  context.lineJoin = context.lineCap = 'round'
  context.textBaseline = 'middle'
  const frames = marks.map(mark => frame(context, mark, picture))
  marks.forEach((mark, i) => {
    const { rect, label, size } = frames[i]
    if (mark.kind !== 'text') {
      context.setLineDash(mark.kind === 'group' ? [10 * s, 7 * s] : [])
      outline(context, mark, rect, s)
      // A light edge under the color reads on any picture.
      context.strokeStyle = mark.color === '#f5b800' ? INK : PAPER
      context.lineWidth = 5 * s
      context.stroke()
      context.strokeStyle = mark.color
      context.lineWidth = 3 * s
      context.stroke()
      context.setLineDash([])
    }
    if (label && mark.text && mark.id !== editing) {
      context.beginPath()
      context.roundRect(label.x, label.y, label.w, label.h, 4 * s)
      context.fillStyle = PAPER
      context.fill()
      context.strokeStyle = mark.color
      context.lineWidth = 1.5 * s
      context.stroke()
      context.fillStyle = INK
      context.font = font(size)
      context.textAlign = 'left'
      context.fillText(mark.text, label.x + 6 * s, label.y + label.h / 2 + s / 2)
    }
  })
  marks.forEach((mark, i) => {
    const { rect, badge } = frames[i]
    if (mark.id === chosen) {
      context.setLineDash([5 * s, 4 * s])
      for (const [color, width] of [[PAPER, 3.5], [CHOSEN, 1.5]] as const) {
        context.strokeStyle = color
        context.lineWidth = width * s
        context.strokeRect(rect.x - 7 * s, rect.y - 7 * s, rect.w + 14 * s, rect.h + 14 * s)
      }
      context.setLineDash([])
    }
    context.beginPath()
    context.arc(badge.x, badge.y, 10 * s, 0, Math.PI * 2)
    context.fillStyle = mark.color
    context.fill()
    context.strokeStyle = PAPER
    context.lineWidth = 1.5 * s
    context.stroke()
    context.fillStyle = mark.color === '#f5b800' ? INK : PAPER
    context.font = font(12.5 * s, 700)
    context.textAlign = 'center'
    context.fillText(String(i + 1), badge.x, badge.y + s / 2)
  })
}

function near(p: Point, a: Point, b: Point) {
  const dx = b.x - a.x, dy = b.y - a.y
  const t = dx || dy ? clamp(((p.x - a.x) * dx + (p.y - a.y) * dy) / (dx * dx + dy * dy), 0, 1) : 0
  return Math.hypot(p.x - a.x - t * dx, p.y - a.y - t * dy)
}
const within = (p: Point, r: Rect) => p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h

/** What is at `p`. `on`: its line, words or number. `inside`: the smallest box, circle or shape around it. */
export function hit(context: CanvasRenderingContext2D, marks: Mark[], picture: Size, p: Point, reach: number) {
  const s = unit(picture)
  let on: Mark | undefined, inside: Mark | undefined
  let area = Infinity
  for (const mark of [...marks].reverse()) {
    const { rect: r, label, badge } = frame(context, mark, picture)
    let touched = Math.hypot(p.x - badge.x, p.y - badge.y) <= 11 * s || !!label && within(p, label)
    if (mark.kind === 'pen' || mark.kind === 'line' || mark.kind === 'arrow') {
      touched ||= mark.at.some((a, i) => near(p, a, mark.at[i + 1] ?? a) <= reach)
    } else if (mark.kind === 'circle') {
      const a = r.w / 2, b = r.h / 2
      const at = Math.hypot((p.x - r.x - a) / a, (p.y - r.y - b) / b)
      touched ||= Math.abs(at - 1) * Math.min(a, b) <= reach
      if (at < 1 && r.w * r.h < area) { inside = mark; area = r.w * r.h }
    } else if (closed(mark.kind)) {
      const around = { x: r.x - reach, y: r.y - reach, w: r.w + reach * 2, h: r.h + reach * 2 }
      const core = { x: r.x + reach, y: r.y + reach, w: r.w - reach * 2, h: r.h - reach * 2 }
      touched ||= within(p, around) && !(core.w > 0 && core.h > 0 && within(p, core))
      if (within(p, r) && r.w * r.h < area) { inside = mark; area = r.w * r.h }
    }
    if (touched) { on = mark; break }
  }
  return { on, inside }
}

/** The mark moved by `dx`, `dy`, as far as the picture goes. */
export function moved(mark: Mark, dx: number, dy: number, picture: Size): Mark {
  const r = span(mark.at)
  dx = clamp(dx, -r.x, picture.w - r.x - r.w)
  dy = clamp(dy, -r.y, picture.h - r.y - r.h)
  return { ...mark, at: mark.at.map(p => ({ x: p.x + dx, y: p.y + dy })) }
}

/** One line for each mark that says something: a comment, or that it stands for a button, a card and so on. */
export function listed(marks: Mark[], general: string) {
  const lines = marks.flatMap((mark, i) => {
    const comment = mark.comment.trim()
    if (!comment && !SHAPES.includes(mark.kind)) return []
    const words = mark.text && mark.kind !== 'text' ? ` "${mark.text}"` : ''
    return [`${i + 1}. ${NAMES[mark.kind]}${words}${comment ? ': ' + comment : ''}`]
  })
  const rest = general.replace(/\s+/g, ' ').trim()
  return rest ? [...lines, 'General: ' + rest] : lines
}
export const written = (marks: Mark[], general: string, name: string) => {
  const lines = listed(marks, general)
  return lines.length ? [`Redline of ${name}:`, ...lines].join('\n') : ''
}

function wrap(context: CanvasRenderingContext2D, text: string, width: number) {
  const out: string[] = []
  let line = ''
  for (let word of text.split(' ')) {
    const next = line ? line + ' ' + word : word
    if (context.measureText(next).width <= width) { line = next; continue }
    if (line) out.push(line)
    // A word wider than the picture is cut.
    while (context.measureText(word).width > width && word.length > 1) {
      let end = word.length - 1
      while (end > 1 && context.measureText(word.slice(0, end)).width > width) end--
      out.push(word.slice(0, end))
      word = word.slice(end)
    }
    line = word
  }
  return [...out, line]
}

/** The PNG that goes to the agent: the picture at its own size with the marks on it and the words below. */
export async function burn(image: HTMLImageElement, marks: Mark[], general: string) {
  await document.fonts.ready
  const picture = { w: image.naturalWidth, h: image.naturalHeight }
  // The strip stays at a reading size under a small picture.
  const s = Math.max(1, unit(picture)), pad = 14 * s, row = 23 * s
  const canvas = document.createElement('canvas')
  // A very small picture gets a margin so that its words can be read.
  canvas.width = Math.max(picture.w, 420)
  const context = canvas.getContext('2d')!
  context.font = font(16 * s, 500)
  const lines = listed(marks, general).flatMap(line => wrap(context, line, canvas.width - pad * 2))
  const strip = lines.length ? Math.ceil(pad * 2 + lines.length * row) : 0
  canvas.height = picture.h + strip
  context.fillStyle = PAPER
  context.fillRect(0, 0, canvas.width, canvas.height)
  context.drawImage(image, 0, 0, picture.w, picture.h)
  paint(context, marks, picture)
  if (strip) {
    context.fillStyle = PAPER
    context.fillRect(0, picture.h, canvas.width, strip)
    context.fillStyle = INK
    context.fillRect(0, picture.h, canvas.width, Math.max(1, s))
    context.font = font(16 * s, 500)
    context.textAlign = 'left'
    context.textBaseline = 'middle'
    lines.forEach((line, i) => context.fillText(line, pad, picture.h + pad + row * (i + .5)))
  }
  return new Promise<Blob>((done, failed) => canvas.toBlob(blob => blob ? done(blob) : failed(new Error('No PNG')), 'image/png'))
}
