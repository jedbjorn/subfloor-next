// The correction gesture: a thing that came back changed arrives a little
// off, notices, and squares up. About 0.95 s, once. Use it for a unit a
// reviewer sent back or a message an agent corrected; never for anything that
// loops, for lists that update on their own, for hover, focus or errors.
import type { Attachment } from 'svelte/attachments'

/** Play the gesture on an element now. */
export function playCorrection(node: Element) {
  node.classList.remove('sf-correct')
  // Restart the animation when the same element is corrected again.
  void (node as HTMLElement).offsetWidth
  node.classList.add('sf-correct')
  node.addEventListener('animationend', () => node.classList.remove('sf-correct'), { once: true })
}

const seen = new WeakMap<Element, unknown>()

/**
 * `{@attach correction(key)}`: plays once each time `key` changes to a new
 * value that is not empty, while the element is on the page. The value an
 * element first appears with plays nothing: only a change that arrives does.
 */
export function correction(key: unknown): Attachment<Element> {
  return node => {
    const known = seen.has(node), before = seen.get(node)
    seen.set(node, key)
    if (known && before !== key && key !== undefined && key !== null && key !== false && key !== 0 && key !== '') {
      playCorrection(node)
    }
  }
}
