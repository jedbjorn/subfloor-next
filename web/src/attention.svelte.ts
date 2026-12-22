import { api, type ProjectBadge } from './api'
import { rollup, type AttentionItem } from './attention'
import { workspace as ws } from './workspace.svelte'
import { exposures } from './exposure.svelte'

// Closed-drawer reads are throttled; the open drawer reads on every state.
const GAP = 15_000
const SLOW = 120_000

class Attention {
  badges = $state.raw<Record<string, ProjectBadge>>({})
  items = $state.raw<AttentionItem[]>([])
  loading = $state(false)
  failed = $state(false)
  levels = $derived(rollup(this.badges, this.items))
  private last = 0
  private request?: AbortController
  private trailing?: ReturnType<typeof setTimeout>

  /** Read project badges and settings items, at most once per GAP unless forced. */
  refresh(force = false) {
    if (!ws.data || ws.stale) return
    const wait = this.last + GAP - Date.now()
    if (!force && wait > 0) {
      this.trailing ??= setTimeout(() => { this.trailing = undefined; this.refresh(true) }, wait)
      return
    }
    clearTimeout(this.trailing)
    this.trailing = undefined
    this.request?.abort()
    const request = this.request = new AbortController()
    this.last = Date.now()
    this.loading = true
    void Promise.allSettled([
      api<Record<string, ProjectBadge>>('/project-badges', undefined, request.signal),
      api<{ items: AttentionItem[] }>('/attention', undefined, request.signal),
      exposures.read(request.signal),
    ]).then(([badges, items]) => {
      if (request.signal.aborted) return
      this.failed = badges.status === 'rejected'
      this.badges = badges.status === 'fulfilled' ? badges.value : {}
      if (items.status === 'fulfilled') this.items = items.value.items
      this.loading = false
    })
  }

  /** A slow timer and tab-return refresh; returns the cleanup. */
  start() {
    const tick = () => { if (!document.hidden) this.refresh(true) }
    const timer = setInterval(tick, SLOW)
    document.addEventListener('visibilitychange', tick)
    return () => {
      clearInterval(timer)
      clearTimeout(this.trailing)
      this.trailing = undefined
      this.request?.abort()
      document.removeEventListener('visibilitychange', tick)
    }
  }
}

export const attention = new Attention()
