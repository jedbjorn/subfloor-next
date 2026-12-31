// The chat status line above the composer: when the chat last spoke, its size
// against its compaction limit, what it has spent, and its cache clock.
// Every number comes from the server (`src/compaction.rs`); nothing here is a setting.

export interface Compaction {
  id: string
  cause: 'automatic' | 'idle' | 'manual'
  status: 'queued' | 'running' | 'done' | 'failed' | 'skipped' | 'cancelled'
  tokens_before: number | null
  tokens_after: number | null
  detail: string | null
  run_id: string | null
  created_at: string
  finished_at: string | null
}

export interface ChatContext {
  provider: string | null
  model: string | null
  last_message_at: string | null
  context_tokens: number | null
  cached_tokens: number | null
  cache_write_tokens: number | null
  context_window: number | null
  limit: number | null
  measured_at: string | null
  model_activity_at: string | null
  burn: number
  cache_minutes: number | null
  idle_minutes: number | null
  idle_auto: boolean
  large: number
  floor: number
  compact: { supported: boolean; available: boolean; busy: boolean; pending: 'queued' | 'running' | null }
  compactions: Compaction[]
  server_time: string
}

/** 950, 18k, 184k, 1.2M */
export function tokens(n: number) {
  if (n < 1000) return String(Math.round(n))
  if (n < 999_500) return Math.round(n / 1000) + 'k'
  const m = n / 1_000_000
  return (m < 9.95 ? m.toFixed(1).replace(/\.0$/, '') : Math.round(m)) + 'M'
}

/** just now, 5 min ago, 3 h ago, 2 d ago */
export function ago(ms: number) {
  const minutes = Math.floor(Math.max(0, ms) / 60_000)
  if (minutes < 1) return 'just now'
  if (minutes < 60) return minutes + ' min ago'
  const hours = Math.floor(minutes / 60)
  if (hours < 48) return hours + ' h ago'
  return Math.floor(hours / 24) + ' d ago'
}

export type Cache =
  | { phase: 'none' }
  | { phase: 'warm'; left: number }
  | { phase: 'near'; left: number }
  | { phase: 'cold' }

/** Minutes before the idle mark at which a large chat is warned. */
export const WARN_MINUTES = 10

/**
 * The cache clock of a large chat. A chat under the floor never gets a nudge;
 * one under the large mark only shows its size. `skew` is server time minus
 * this device's time.
 */
export function cache(c: ChatContext, now: number, skew = 0): Cache {
  const size = c.context_tokens
  if (size === null || size < c.floor || size < c.large) return { phase: 'none' }
  if (!c.model_activity_at || !c.cache_minutes || !c.idle_minutes) return { phase: 'none' }
  const age = (now + skew - Date.parse(c.model_activity_at)) / 60_000
  const left = Math.max(0, Math.ceil(c.cache_minutes - age))
  if (age >= c.cache_minutes) return { phase: 'cold' }
  if (age >= c.idle_minutes - WARN_MINUTES) return { phase: 'near', left }
  return { phase: 'warm', left }
}

/** "184k of 500k", or of the window when no limit applies. */
export function size(c: ChatContext) {
  if (c.context_tokens === null) return null
  const of = c.limit ?? c.context_window
  return tokens(c.context_tokens) + (of ? ' of ' + tokens(of) : '')
}

const receipts = { automatic: 'Compacted at limit', idle: 'Compacted while idle', manual: 'Compacted' }

/** The transcript marker of one compaction, or nothing for one that never ran. */
export function marker(k: Compaction) {
  if (k.status === 'done') {
    const sizes = k.tokens_before !== null && k.tokens_after !== null
      ? tokens(k.tokens_before) + ' → ' + tokens(k.tokens_after)
      : k.tokens_after !== null ? 'now ' + tokens(k.tokens_after) : ''
    return { ok: true, text: [receipts[k.cause], sizes, k.cause === 'manual' && 'Manual'].filter(Boolean).join(' · ') }
  }
  if (k.status === 'failed') return { ok: false, text: 'Compaction failed' + (k.detail ? ' · ' + k.detail : '') }
  return null
}

/** Why Compact is unavailable, or nothing when it can run. */
export function blocked(c: ChatContext) {
  if (c.compact.pending) return 'Compacting…'
  if (c.compact.busy) return 'Compact when this turn finishes.'
  if (!c.compact.available) return 'No saved session to compact yet.'
  if (c.context_tokens !== null && c.context_tokens < c.floor) return 'Compact helps once a chat passes ' + tokens(c.floor) + '.'
  return null
}
