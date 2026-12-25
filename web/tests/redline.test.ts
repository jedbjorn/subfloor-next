import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { frame, TEXT, unit, type Kind, type Mark, type Rect, type Size } from '../src/redline.ts'

// The widest letters there are: each as wide as its size.
const context = { font: '', measureText(text: string) { return { width: text.length * parseFloat(this.font.split(' ')[1]) } } } as unknown as CanvasRenderingContext2D
const inside = (r: Rect, of: Size) => r.x >= -.01 && r.y >= -.01 && r.x + r.w <= of.w + .01 && r.y + r.h <= of.h + .01

test('thirty characters are inside the picture and clear of the number, on any picture and near any edge', () => {
  const kinds: Kind[] = ['box', 'circle', 'text', 'button', 'dropdown', 'card', 'group', 'header', 'footer']
  for (const [w, h] of [[390, 3000], [1366, 8000], [1366, 850], [2600, 420], [320, 200]]) {
    for (const x of [0, w / 2, w - 4]) for (const y of [0, h / 2, h - 4]) for (const kind of kinds) {
      const mark: Mark = { id: 1, kind, color: '#000', at: [{ x, y }, { x: Math.min(w, x + 4), y: Math.min(h, y + 40) }], text: 'W'.repeat(TEXT), comment: '' }
      const { label, badge, size } = frame(context, mark, { w, h })
      const where = `${kind} at ${x},${y} on ${w}x${h}`, s = unit({ w, h })
      assert(label && inside(label, { w, h }), where + ': ' + JSON.stringify(label))
      assert(label.w >= TEXT * size, where + ': the label holds its words')
      const words = { x: label.x + 5 * s, y: label.y + 4 * s, w: label.w - 10 * s, h: label.h - 8 * s }
      const off = Math.hypot(badge.x - Math.min(Math.max(badge.x, words.x), words.x + words.w), badge.y - Math.min(Math.max(badge.y, words.y), words.y + words.h))
      assert(off >= 10 * s - .01, where + ': the number covers the words')
    }
  }
})

test('a small picture takes small marks, and a long strip does not take huge ones', () => {
  assert.equal(unit({ w: 320, h: 200 }), .6)
  assert.equal(unit({ w: 800, h: 600 }), 1)
  assert.equal(unit({ w: 2400, h: 1600 }), 2)
  assert.equal(unit({ w: 390, h: 3000 }), 1.3)
})
