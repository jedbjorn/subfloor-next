// The words for the model that runs next. Which one it is, the host says:
// see src/models/next.rs and nextLead.svelte.ts.
type Lead = { provider: 'codex' | 'claude' | 'opencode'; model: string | null; effort: string | null }

/** A lead passed over, and why. `until`: when its limit starts over, in unix seconds. */
export type Passed = Lead & {
  why: 'full' | 'signed_out' | 'unavailable' | 'unread'
  used?: number
  until?: number | null
}
export interface Next {
  /** Null when no model can run. */
  lead: Lead | null
  passed: Passed[]
  /** What the turn would say when no model can run. */
  stopped: string | null
  /** Seconds until time alone can change this answer. */
  again: number | null
}

const providers = { codex: 'Codex', claude: 'Claude Code', opencode: 'OpenCode' }
const known = /^(?:claude-)?(fable|opus|sonnet|haiku)(?:-[\d-]+)?(?:-latest)?$|^gpt-[\d.]+-(astra|sol|luna)$/

/** What people call it: `gpt-6.2-sol` is Sol. Any other id stays, without its provider. */
export function modelName(lead: Lead) {
  if (!lead.model) return providers[lead.provider] + ' default'
  const id = lead.model.replace(/^.*\//, '')
  const found = known.exec(id)
  const name = found?.[1] ?? found?.[2]
  return name ? name[0].toUpperCase() + name.slice(1) : id
}

export function modelLine(lead: Lead) {
  return modelName(lead) + (lead.effort ? ' - ' + lead.effort : '')
}

/** The time today, or the day with it. */
export function clock(seconds: number, now: Date) {
  const at = new Date(seconds * 1000)
  const time = at.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  return at.toDateString() === now.toDateString() ? time
    : at.toLocaleDateString(undefined, { day: 'numeric', month: 'short' }) + ', ' + time
}

/** "Sol is at its limit until 14:00" */
export function whyPassed(lead: Passed, now = new Date()) {
  const name = modelName(lead)
  if (lead.why === 'signed_out') return name + ' is not available: ' + providers[lead.provider] + ' is signed out'
  if (lead.why === 'unavailable') return name + ' is not available'
  if (lead.why === 'unread') return name + ' has no current usage reading'
  const used = lead.used ?? 100
  return name + (used >= 100 ? ' is at its limit' : ' is at ' + Math.floor(used) + '% usage') +
    (lead.until ? ' until ' + clock(lead.until, now) : '')
}
