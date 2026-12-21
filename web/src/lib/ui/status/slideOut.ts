// The slide-out's behaviour. CSS does the movement: on hover after 90 ms, so
// sweeping down a list does not set every row off, and on keyboard focus.
// This picks the side, and lets Escape shut the open label.

export type Side = 'auto' | 'l' | 'r'

/** The box a label must stay inside: a marked panel, or the nearest ancestor that clips. */
function panel(node: Element) {
  const marked = node.closest('[data-panel]')
  if (marked) return marked.getBoundingClientRect()
  for (let el = node.parentElement; el; el = el.parentElement) {
    if (el.localName === 'dialog') return el.getBoundingClientRect()
    if (/auto|hidden|scroll|clip/.test(getComputedStyle(el).overflowX)) return el.getBoundingClientRect()
  }
  return document.documentElement.getBoundingClientRect()
}

/**
 * Open away from the panel edge: left only when the label does not fit on the
 * right. In a panel too narrow for the label on either side (a rail), the
 * label would be cut off: the sign keeps its words as an ordinary tooltip.
 */
export function side(node: Element) {
  if (node.getAttribute('data-dir') !== 'auto') return
  // Shut, the label is as wide as its sign: its words say how far it will reach.
  const words = node.querySelector<HTMLElement>('.sig-l > span')
  if (!words) return
  const box = panel(node), sign = node.getBoundingClientRect()
  const reach = words.offsetWidth + 20
  const right = box.right - sign.right, left = sign.left - box.left
  node.classList.toggle('sig--l', right < reach && left > right)
  const tip = right < reach && left < reach
  if (tip) node.setAttribute('title', node.getAttribute('aria-label') ?? '')
  else if (node.classList.contains('sig--tip')) node.removeAttribute('title')
  node.classList.toggle('sig--tip', tip)
}

const sign = (target: EventTarget | null) => target instanceof Element ? target.closest('.sig') : null
/** Signs inside a control open with that control's focus. */
const within = (target: EventTarget | null) =>
  target instanceof Element ? target.querySelectorAll('.sig--embedded') : []

let wired = false
function wire() {
  if (wired) return
  wired = true
  document.addEventListener('pointerover', e => { const el = sign(e.target); if (el) side(el) })
  document.addEventListener('focusin', e => {
    const el = sign(e.target)
    if (el) side(el)
    for (const inner of within(e.target)) side(inner)
  })
  document.addEventListener('pointerout', e => {
    const el = sign(e.target)
    if (el && !(e.relatedTarget instanceof Node && el.contains(e.relatedTarget))) el.classList.remove('is-shut')
  })
  document.addEventListener('focusout', e => {
    sign(e.target)?.classList.remove('is-shut')
    for (const inner of within(e.target)) inner.classList.remove('is-shut')
  })
  // Escape shuts the open label. With keyboard focus on the sign itself the
  // key stops there, so a dialog behind it stays open.
  document.addEventListener('keydown', e => {
    if (e.key !== 'Escape') return
    const own = document.activeElement?.matches('.sig:focus-visible:not(.is-shut)')
    for (const el of document.querySelectorAll('.sig:hover, .sig:focus-visible, :focus-visible .sig--embedded')) {
      el.classList.add('is-shut')
    }
    if (own) {
      e.preventDefault()
      e.stopPropagation()
    }
  }, true)
  addEventListener('resize', () => { for (const el of document.querySelectorAll('.sig')) side(el) })
}

/** Attach to a sign: settles its side before anyone points, so the first opening grows from the sign. */
export function slideOut(node: Element) {
  wire()
  const frame = requestAnimationFrame(() => side(node))
  return () => cancelAnimationFrame(frame)
}
