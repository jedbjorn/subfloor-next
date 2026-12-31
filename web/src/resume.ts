import type { Run } from './api'
import { clock } from './nextModel.ts'

/** How a pause line names its time (`clock` in src/runner/limits.rs). */
const stamp = /(?:\d{1,2} [A-Z][a-z]{2} )?\d\d:\d\d UTC/

type Paused = { resume_ms?: number | null, limited?: { reset_at: number | null } | null }

/** A paused turn's line with its time on the page's own clock, from the time sent beside it. */
export function pauseLine(line: string, paused: Paused, now = new Date()) {
  const at = paused.resume_ms ?? (paused.limited?.reset_at && paused.limited.reset_at * 1000)
  return at ? line.replace(stamp, clock(at / 1000, now)) : line
}

/** The quiet line on a turn that went on after a break. Another model says so itself (`route_reason`). */
export function resumeLine(run: Pick<Run, 'resume' | 'resume_ms' | 'status'> & { route_reason?: string | null }) {
  if (!run.resume || run.resume_ms) return ''
  if (run.resume === 'restart') return 'Resumed after a restart'
  if (run.resume === 'sleep') return 'Resumed after the computer slept'
  if (run.resume === 'limit' && !run.route_reason && run.status !== 'blocked' && run.status !== 'cancelled') {
    return 'Resumed after a usage limit'
  }
  return ''
}
