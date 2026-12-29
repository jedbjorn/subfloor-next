import { api, type ProjectBadge } from './api'
import { rollup, type AttentionItem } from './attention'
import { workspace as ws } from './workspace.svelte'
import type { ProjectActivity } from './activitySignals'
import { exposures } from './exposure.svelte'

// Closed and hover-preview reads are throttled. Explicit opening refreshes immediately.
const GAP = 15_000
const SLOW = 45_000

class Attention {
  badges = $state.raw<Record<string, ProjectBadge>>({})
  items = $state.raw<AttentionItem[]>([])
  activity = $state.raw<Record<string, ProjectActivity>>({})
  loading = $state(false)
  failed = $state(false)
  levels = $derived(rollup(this.badges, this.items))
  private last = 0
  private request?: AbortController
  private trailing?: ReturnType<typeof setTimeout>

  /** A finding changed status on the server: let the next workspace read refresh the counts. */
  invalidate() {
    this.last = 0
  }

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
      api<{ items: AttentionItem[]; activity: Record<string, ProjectActivity> }>('/attention', undefined, request.signal),
      exposures.read(request.signal),
    ]).then(([badges, items]) => {
      if (request.signal.aborted) return
      this.failed = badges.status === 'rejected' || items.status === 'rejected'
      this.badges = badges.status === 'fulfilled' ? badges.value : {}
      if (items.status === 'fulfilled') {
        this.items = items.value.items
        this.activity = items.value.activity
      } else this.activity = {}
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
