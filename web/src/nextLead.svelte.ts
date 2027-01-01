import { api } from './api'
import type { Fallback, Lead } from './models.svelte'
import type { Next } from './nextModel'
import { workspace as ws } from './workspace.svelte'

/** A lead and what stands behind it, as a launch sends them. */
export interface Asked { primary: Lead; fallback: Fallback | null }

const keyOf = (asked: Asked) => JSON.stringify([asked.primary.provider, asked.primary.model, asked.primary.effort, asked.fallback])

// The host decides which model runs. This keeps its answers for what is on
// screen: all in one read, again with each workspace refresh, and once more
// when a limit starts over. What someone opens asks for `fresh`: the host then
// takes readings older than a few minutes again, and the workspace hears of it.
class NextLeads {
  private answers = $state.raw<Record<string, Next>>({})
  private failed = $state(false)
  private shown = new Map<string, { asked: Asked; count: number }>()
  private queued = false
  private fresh = false
  private version = 0
  private timer?: ReturnType<typeof setTimeout>

  answer(asked: Asked): Next | undefined {
    return this.answers[keyOf(asked)] ??
      // Nothing stands behind it, or the host did not answer: the first one it is.
      (!asked.fallback || this.failed ? { lead: asked.primary, passed: [], stopped: null, again: null } : undefined)
  }

  constructor() {
    document.addEventListener('visibilitychange', () => {
      if (document.hidden || !this.shown.size) return
      this.fresh = true
      this.ask()
    })
  }

  show(asked: Asked, opened: boolean) {
    if (opened) this.fresh = true
    const key = keyOf(asked)
    const row = this.shown.get(key) ?? { asked, count: 0 }
    row.count++
    this.shown.set(key, row)
    this.ask()
    return () => {
      if (!--row.count) this.shown.delete(key)
      if (!this.shown.size) clearTimeout(this.timer)
    }
  }

  private ask() {
    if (this.queued) return
    this.queued = true
    queueMicrotask(() => { this.queued = false; void this.read() })
  }

  private async read() {
    const rows = [...this.shown]
    if (!rows.length) return
    const version = ++this.version
    const fresh = this.fresh ? '&fresh=true' : ''
    this.fresh = false
    clearTimeout(this.timer)
    try {
      const next = await api<Next[]>('/models/next?leads=' + encodeURIComponent(JSON.stringify(rows.map(([, row]) => row.asked))) + fresh, undefined, AbortSignal.timeout(15_000))
      if (version !== this.version) return
      this.answers = { ...this.answers, ...Object.fromEntries(rows.map(([key], i) => [key, next[i]])) }
      this.failed = false
      const again = Math.min(...next.flatMap(n => n.again ?? []))
      // The longest timer a browser keeps is under 25 days.
      if (Number.isFinite(again) && this.shown.size) this.timer = setTimeout(() => this.ask(), Math.min(again, 86_400) * 1000)
    } catch {
      if (version === this.version) this.failed = true
    }
  }
}
const leads = new NextLeads()

/** The host's answer for what a component shows. Call while it is set up. `chat`: another one was opened. */
export function nextLeads(asked: () => (Asked | undefined)[], chat = () => ws.route.conversation ?? ws.route.draft) {
  // The same question asks again only when the workspace was read again.
  const key = $derived(JSON.stringify(asked().filter(a => a)))
  const now = $derived(key + chat())
  let seen = ''
  $effect(() => {
    void ws.anywhere('queue', 'settings', 'server')
    const opened = now !== seen
    seen = now
    const stop = (JSON.parse(key) as Asked[]).map(one => leads.show(one, opened))
    return () => stop.forEach(end => end())
  })
  return { get all() { return asked().map(one => one && leads.answer(one)) } }
}

export function nextLead(asked: () => Asked | undefined, chat?: () => string | undefined) {
  const next = nextLeads(() => [asked()], chat)
  return { get value() { return next.all[0] } }
}
