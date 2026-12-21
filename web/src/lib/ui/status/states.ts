// The status language. Three levels, told apart by form:
//   settled    a grey glyph, no container: nothing to do
//   motion     a plain glyph, no container: blue moving, amber off, red failed, grey waiting
//   attention  a solid sign whose shape says the kind, with a label that slides out:
//              an amber triangle with "!" is waiting on you, a red stop sign is blocked
// A warning is in motion: something is off and work goes on, so it is a plain
// amber glyph with a tooltip, and it is never counted in the header.
import type { Glyph, Shape } from './icons'

export type StatusLevel = 'settled' | 'motion' | 'attention'
export type StatusTone = 'settled' | 'quiet' | 'info' | 'live' | 'warn' | 'stop'
export type StatusState =
  | 'done' | 'locked' | 'connected' | 'stopped'
  | 'working' | 'waiting' | 'review' | 'returned' | 'failed' | 'unlocked' | 'offline' | 'warning'
  | 'you' | 'blocked'

export type StatusDefinition = {
  level: StatusLevel
  tone: StatusTone
  /** The default words: the tooltip or slide-out label and the accessible name. */
  label: string
} & ({ glyph: Glyph; shape?: undefined } | { shape: Shape; glyph?: undefined })

export const states: Record<StatusState, StatusDefinition> = {
  done:      { level: 'settled',   glyph: 'check',     tone: 'settled', label: 'Done' },
  locked:    { level: 'settled',   glyph: 'lock',      tone: 'settled', label: 'Locked' },
  connected: { level: 'settled',   glyph: 'link',      tone: 'settled', label: 'Connected' },
  // Not in the approved set of fourteen: the failed cross in settled grey,
  // for work someone stopped on purpose. Nothing to do, and it did not finish.
  stopped:   { level: 'settled',   glyph: 'x',         tone: 'settled', label: 'Cancelled' },
  working:   { level: 'motion',    glyph: 'working',   tone: 'live',    label: 'Working' },
  waiting:   { level: 'motion',    glyph: 'hourglass', tone: 'quiet',   label: 'Waiting' },
  review:    { level: 'motion',    glyph: 'clipboard', tone: 'info',    label: 'In review' },
  returned:  { level: 'motion',    glyph: 'return',    tone: 'info',    label: 'Sent back' },
  failed:    { level: 'motion',    glyph: 'x',         tone: 'stop',    label: 'Check failed' },
  unlocked:  { level: 'motion',    glyph: 'unlock',    tone: 'quiet',   label: 'Unlocked' },
  offline:   { level: 'motion',    glyph: 'link-off',  tone: 'warn',    label: 'Offline' },
  warning:   { level: 'motion',    glyph: 'asterisk',  tone: 'warn',    label: 'Warning' },
  you:       { level: 'attention', shape: 'triangle',  tone: 'warn',    label: 'Needs you' },
  blocked:   { level: 'attention', shape: 'stop',      tone: 'stop',    label: 'Blocked' },
}

const rank: Record<StatusLevel, number> = { settled: 0, motion: 1, attention: 2 }
// Within a level: red before amber, a stop before waiting on you.
const weight: Partial<Record<StatusState, number>> = { blocked: 2, you: 1, failed: 4, offline: 3, warning: 3, returned: 2, working: 1 }

/** One status per row: the most serious of several wins. */
export function mostSerious(...list: (StatusState | undefined | null | false)[]): StatusState | undefined {
  let top: StatusState | undefined
  for (const state of list) {
    if (!state) continue
    if (!top) { top = state; continue }
    const a = states[state], b = states[top]
    if (rank[a.level] > rank[b.level] ||
      (rank[a.level] === rank[b.level] && (weight[state] ?? 0) > (weight[top] ?? 0))) top = state
  }
  return top
}

/** A slide-out label holds at most 26 characters: "status · cause". */
export const LABEL_LIMIT = 26
