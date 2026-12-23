import type { Run } from './api'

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
