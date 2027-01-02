import { api, type ProjectBadge } from './api'
import { rollup, type AttentionItem } from './attention'
import { workspace as ws } from './workspace.svelte'
import type { ProjectActivity } from './activitySignals'
import { exposures } from './exposure.svelte'

// Closed and hover-preview reads are throttled. Explicit opening refreshes immediately.
const GAP = 15_000

class Attention {
  badges = $state.raw<Record<string, ProjectBadge>>({})
  items = $state.raw<AttentionItem[]>([])
  activity = $state.raw<Record<string, ProjectActivity>>({})
  loading = $state(false)
  failed = $state(false)
  levels = $derived(rollup(this.badges, this.items))
  private last = 0
  private request?: AbortController
  private expiry?: ReturnType<typeof setTimeout>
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
      api<{ items: AttentionItem[]; activity: Record<string, ProjectActivity>; refresh_in?: number }>('/attention', undefined, request.signal),
    ]).then(([badges, items]) => {
      if (request.signal.aborted) return
      this.failed = badges.status === 'rejected' || items.status === 'rejected'
      this.badges = badges.status === 'fulfilled' ? badges.value : {}
      if (items.status === 'fulfilled') {
        this.items = items.value.items
        this.activity = items.value.activity
        clearTimeout(this.expiry)
        if (items.value.refresh_in != null) {
          this.expiry = setTimeout(() => {
            this.refresh(true)
          }, Math.min(2_147_483_647, Math.max(100, items.value.refresh_in)))
        }
      } else this.activity = {}
      this.loading = false
    })
  }

  start() {
    const stopExposures = $effect.root(() => {
      $effect(() => {
        if (!ws.anywhere('attention', 'settings') || ws.stale) return
        const controller = new AbortController()
        let timer: ReturnType<typeof setTimeout>
        function read() {
          void exposures.read(controller.signal).then(delay => {
            if (delay == null || controller.signal.aborted) return
            timer = setTimeout(read, Math.max(100, delay))
          }).catch(() => {})
        }
        read()
        return () => { controller.abort(); clearTimeout(timer) }
      })
    })
    return () => {
      clearTimeout(this.expiry)
      clearTimeout(this.trailing)
      this.trailing = undefined
      this.request?.abort()
      stopExposures()
    }
  }
}

export const attention = new Attention()
