import { api } from './api'
import { attention } from './attention.svelte'
import { workspace as ws } from './workspace.svelte'

// Observe the receipt itself. A long reply can put the file, the saved
// document and the finished-work message in three different viewports.
const visible = new Set<HTMLElement>()
let timer: ReturnType<typeof setTimeout> | undefined
let sending = false
const observer = new IntersectionObserver(entries => {
  for (const entry of entries) {
    const node = entry.target as HTMLElement
    if (entry.isIntersecting && node.dataset.result) visible.add(node)
    else visible.delete(node)
  }
  schedule()
})

function schedule(delay = 200) {
  if (!timer && !sending && visible.size) timer = setTimeout(flush, delay)
}

// A covered or background window may sit unchanged for hours.
window.addEventListener('focus', () => schedule())
document.addEventListener('visibilitychange', () => schedule())

function exposed(node: HTMLElement, chat: string) {
  const box = node.closest<HTMLElement>('[data-result-chat]')
  if (!node.isConnected || box?.dataset.resultChat !== chat) return false
  const area = box.getBoundingClientRect()
  const rect = node.getBoundingClientRect()
  const top = Math.max(0, area.top, rect.top)
  const bottom = Math.min(innerHeight, area.bottom, rect.bottom)
  // Recheck actual geometry after scrolling, loading older turns or a
  // route change. A boundary pixel or a covered message doesn't count.
  if (bottom - top < Math.min(12, rect.height)) return false
  return node.contains(document.elementFromPoint((rect.left + rect.right) / 2, (top + bottom) / 2))
}

async function flush() {
  timer = undefined
  const chat = ws.thread?.id
  if (!visible.size || document.visibilityState !== 'visible' || !document.hasFocus()) return
  if (!chat || ws.loading || ws.stale || document.querySelector('dialog[open]')) {
    schedule(1000)
    return
  }
  const nodes = [...visible].filter(el => exposed(el, chat)).slice(0, 100)
  if (!nodes.length) { schedule(1000); return }
  const results = [...new Set(nodes.map(el => el.dataset.result!))]
  sending = true
  let retry = false
  try {
    await api('/conversations/' + chat + '/seen', { results }, AbortSignal.timeout(10_000))
    for (const node of nodes) {
      if (results.includes(node.dataset.result!)) {
        observer.unobserve(node)
        visible.delete(node)
      }
    }
    // The private change event refreshes the agent and chat. Don't leave
    // the same result in the switcher until the normal throttle elapses.
    attention.refresh(true)
  } catch {
    // Revalidate the actual foreground items before retrying.
    retry = true
  } finally {
    sending = false
    schedule(retry ? 5000 : 200)
  }
}

/** Only a mounted transcript can supply a chat, never Review or Docs. */
export function result(id?: string) {
  if (!id) return
  return (node: HTMLElement) => {
    if (!node.closest('[data-result-chat]')) return
    node.dataset.result = id
    observer.observe(node)
    return () => {
      observer.unobserve(node)
      visible.delete(node)
      delete node.dataset.result
    }
  }
}
