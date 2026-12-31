// What the server last read of a pull request it opened, in few words.
// Pending is work in motion, red is a check that failed, a lost GitHub
// connection waits on a person (the triangle). Waiting is never red.
import type { StatusState } from './lib/ui/status/states.ts'
import type { MergeView } from './merge.ts'

export type PullWatch = {
  number: number
  state: 'open' | 'closed' | 'merged'
  draft: boolean
  /** REV approved exactly the tree at the PR's head. */
  reviewed: boolean
  head: string
  head_moved: boolean
  checks: { state: 'pending' | 'red' | 'green' | 'none'; total: number; done: number; failing: string[] }
  mergeable: string | null
  checked_at: number | null
  next_check_at: number | null
  problem: { kind: 'unreachable' | 'rate_limited' | 'access_lost'; since: number } | null
  /** Null while a pull request the host did not open is open: it is merged on GitHub. */
  merge?: MergeView | null
}

/** One line: a status state (none for plain words) and its words. */
export type Line = { state?: StatusState; label: string }

/** A clock time for "since 14:02", or a short date when it was not today. */
export function clock(ms: number, now = Date.now()) {
  const d = new Date(ms)
  if (d.toDateString() === new Date(now).toDateString()) {
    return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  }
  return d.toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
}

export function headline(w: PullWatch): Line {
  if (w.state === 'merged') return { state: 'done', label: 'Pull request merged' }
  if (w.state === 'closed') return { state: 'stopped', label: 'Pull request closed' }
  return w.reviewed ? { state: 'done', label: 'Pull request open' } : { state: 'waiting', label: (w.draft ? 'Draft pull request' : 'Pull request') + ' · not reviewed' }
}

/** How an open PR stands on GitHub. Some repositories have no drafts, so one that is not a draft
 * is ready for review only once REV approved it. */
export function stands(w: Pick<PullWatch, 'draft' | 'reviewed'>) {
  return (w.draft ? 'Draft' : w.reviewed ? 'Ready for review' : 'Open') + (w.reviewed ? '' : ' · Not reviewed')
}

/** The checks at the current head. Only meaningful while the PR is open. */
export function checksLine(w: PullWatch): Line {
  const c = w.checks
  switch (c.state) {
    case 'green': return { state: 'done', label: 'Checks passed' }
    case 'red': return { state: 'failed', label: c.failing.length ? 'Checks failed · ' + c.failing.join(', ') : 'Checks failed' }
    case 'none': return { label: 'No checks on this PR' }
    default:
      return c.total ? { state: 'working', label: `Checks running · ${c.done} of ${c.total}` }
        : { state: 'waiting', label: 'Waiting for checks' }
  }
}

/** Why the server can't read GitHub right now, if it can't. */
export function problemLine(w: PullWatch, time = clock): Line | undefined {
  const p = w.problem
  if (!p) return undefined
  if (p.kind === 'access_lost') return { state: 'you', label: 'GitHub access lost · Check Settings → GitHub, then Check now' }
  if (p.kind === 'rate_limited') {
    return { state: 'waiting', label: 'GitHub rate limit' + (w.next_check_at ? ' · Next check ' + time(w.next_check_at) : '') }
  }
  return { state: 'offline', label: 'GitHub unreachable since ' + time(p.since) + ' · Retrying' }
}

/** Facts beside the checks: someone pushed to the branch, or GitHub can't merge it. */
export function notes(w: PullWatch): Line[] {
  const out: Line[] = []
  if (w.state !== 'open') return out
  if (w.head_moved) out.push({ state: 'warning', label: w.reviewed ? 'New commits on GitHub since approval' : 'New commits on GitHub' })
  if (w.mergeable === 'dirty') out.push({ state: 'warning', label: 'Merge conflicts' })
  else if (w.mergeable === 'behind') out.push({ label: 'Behind the base branch' })
  else if (w.mergeable === 'blocked') out.push({ label: 'Blocked by repository rules' })
  return out
}

/** The heartbeat: when a read last succeeded. */
export function heartbeat(w: PullWatch, time = clock) {
  return w.checked_at ? 'Checked ' + time(w.checked_at) : 'Not checked yet'
}

/** The compact form for a sprint card or the run page (at most 26 characters). */
export function chip(w: PullWatch): Line {
  if (w.state === 'merged') return { state: 'done', label: 'Merged' }
  if (w.state === 'closed') return { state: 'stopped', label: 'Closed' }
  if (w.problem?.kind === 'access_lost') return { state: 'you', label: 'GitHub access lost' }
  if (w.problem?.kind === 'unreachable') return { state: 'offline', label: 'GitHub unreachable' }
  const c = w.checks
  switch (c.state) {
    case 'green': return { state: 'done', label: 'CI passed' }
    case 'red': return { state: 'failed', label: 'CI failed' }
    case 'none': return { label: 'No CI' }
    default: return c.total ? { state: 'working', label: `CI ${c.done}/${c.total}` } : { state: 'waiting', label: 'CI waiting' }
  }
}
