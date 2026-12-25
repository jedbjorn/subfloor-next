// The marks on the picture in view. They live as long as the viewer is open: nothing is saved.
import { COLORS, MOST, type Kind, type Mark, type Point } from './redline'

let last = 0
export class Markup {
  marks = $state<Mark[]>([])
  general = $state('')
  tool = $state<Kind>('box')
  color = $state(COLORS[0].value)
  selected = $state<number>()
  /** The mark whose words are being typed. */
  editing = $state<number>()
  past = $state.raw<Mark[][]>([])
  /** Gives the keys back to the picture. The stage sets it. */
  refocus = () => {}
  full = $derived(this.marks.length >= MOST)
  chosen = $derived(this.marks.find(m => m.id === this.selected))

  find(id?: number) {
    return this.marks.find(m => m.id === id)
  }

  /** Call before a change that undo takes back. */
  keep() {
    this.past = [...this.past, $state.snapshot(this.marks) as Mark[]]
  }

  /** The step kept last turned out to change nothing. */
  unkeep() {
    this.past = this.past.slice(0, -1)
  }

  add(at: Point[]) {
    this.keep()
    const id = ++last
    this.marks.push({ id, kind: this.tool, color: this.color, at, text: '', comment: '' })
    this.selected = id
    return this.marks.at(-1)!
  }

  remove(id: number) {
    this.keep()
    this.marks = this.marks.filter(m => m.id !== id)
    this.selected = this.editing = undefined
  }

  /** Takes back the last step. Comments typed since stay with their marks. */
  undo() {
    const before = this.past.at(-1)
    if (!before) return
    this.unkeep()
    this.marks = before.map(m => ({ ...m, comment: this.find(m.id)?.comment ?? m.comment }))
    this.selected = this.editing = undefined
  }
}
