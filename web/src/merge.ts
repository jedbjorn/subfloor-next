// Merging a pull request the server opened: who said so, what it waits on,
// and what happened after. Waiting on GitHub or CI is motion, never red; an
// approval only a person can give on GitHub is the needs-you triangle.
import type { StatusState } from './lib/ui/status/states.ts'
import type { MergeWait } from './api'

export type MergeView = {
  grant: { id: string; kind: 'pr' | 'sprint'; by: string; by_owner: boolean; via: 'button' | 'cli' | 'chat' | 'launch'; at: number } | null
  wait: Wait | null
  reason: string | null
  held?: string
  merge: {
    state: 'merging' | 'merged'
    sha: string | null
    at: number | null
    by_host: boolean
    branch_deleted: boolean
    checkout: Checkout | null
    note: string | null
    integration: { id: string; status: 'queued' | 'running' | 'cancelled' | 'blocked' | 'passed' | 'failed' } | null
  } | null
}

export type Wait = 'checks_running' | 'checks_failed' | 'approval' | 'blocked' | 'rule' | 'behind' | 'conflicted'
  | 'head_moved' | 'github' | 'closed' | 'binding' | 'authority' | 'approval_changed' | 'refused' | 'review'
  | 'overlaps' | 'answered' | 'paused'
export type Checkout = 'updated' | 'current' | 'dirty' | 'other_branch' | 'diverged' | 'filters' | 'off' | 'unavailable'

/** Waits that a word given for a whole sprint does not end. */
const held = { overlaps: 'the default branch changed the same files', answered: 'your answer came after the review' }

/** Why an allowed merge still needs the click on the pull request itself. */
export function heldMerge(view: MergeView): string | undefined {
  if (view.merge || view.grant?.kind === 'pr') return
  return view.wait === 'overlaps' || view.wait === 'answered' ? held[view.wait] : undefined
}

/** An approved pull request that waits for the person's own word. */
export function yourMerge(pr: { state: string; merge?: MergeView | null } | undefined) {
  return pr?.state === 'open' && !!pr.merge && (!pr.merge.grant || !!heldMerge(pr.merge)) && !pr.merge.merge
}

/** A finished pull request that goes no further without the person: their word, or their approval on GitHub. */
export function needsPerson(pr: { state: string; merge?: MergeView | null } | undefined) {
  return yourMerge(pr) || (pr?.state === 'open' && !!pr.merge && !pr.merge.merge && (pr.merge.wait === 'approval' || pr.merge.wait === 'blocked'))
}

/** What a merge in Check in waits for. */
export function mergeWords({ wait, why }: Pick<MergeWait, 'wait' | 'why'>) {
  if (why) return 'Look before you merge: ' + held[why]
  if (wait === 'blocked') return 'Blocked on GitHub'
  if (wait === 'approval') return 'Needs your approval on GitHub'
  return 'Ready to merge'
}

export type Line = { state?: StatusState; label: string }

/** Who gave merge authority, in two or three words. */
export function grantedBy(view: MergeView): string | undefined {
  const g = view.grant
  if (!g) return
  if (g.kind === 'sprint') return 'by sprint launch'
  return g.by_owner ? 'by you' : 'by ' + g.by
}

/** What a granted merge waits on, in a few words. */
export function waitLine(view: MergeView): Line | undefined {
  if (view.merge?.state === 'merged') return
  if (view.held) return { state: 'waiting', label: view.held }
  if (view.merge?.state === 'merging') return { state: 'working', label: 'Merging' }
  const named = view.reason ? ' · ' + view.reason : ''
  switch (view.wait) {
    case null: return view.grant ? { state: 'waiting', label: 'Merge when ready' } : undefined
    case 'paused': return { state: 'waiting', label: 'Paused · not merging' }
    case 'overlaps':
    case 'answered': {
      const why = heldMerge(view)
      return why ? { state: 'you', label: 'Merge it yourself: ' + why } : { state: 'waiting', label: 'Merge when ready' }
    }
    case 'review': return { state: 'waiting', label: 'Waiting for REV' }
    case 'checks_running': return { state: 'waiting', label: 'Waiting for checks' }
    case 'checks_failed': return { state: 'waiting', label: 'Checks failed · waiting for green' }
    case 'approval': return { state: 'you', label: 'Needs your approval on GitHub' }
    case 'blocked': return { state: 'you', label: 'Blocked on GitHub · approve it or check its rules' }
    case 'rule': return { state: 'waiting', label: 'Blocked by a repository rule' + named }
    case 'behind': return { state: 'waiting', label: 'Behind the base branch · waiting for a sync' }
    case 'conflicted': return { state: 'waiting', label: 'Conflicts with the base branch · waiting for a fix' }
    case 'head_moved': return { state: 'warning', label: 'Head changed since approval · not merging' }
    case 'github': return { state: 'waiting', label: 'Waiting for GitHub' + named }
    case 'closed': return { state: 'stopped', label: 'Pull request closed' }
    case 'binding': return { state: 'warning', label: 'GitHub connection changed · grant again' }
    case 'authority': return { state: 'warning', label: 'Merge approval lapsed · grant again' }
    case 'approval_changed': return { state: 'warning', label: 'Approval changed · not merging' }
    case 'refused': return { state: 'waiting', label: 'GitHub refused' + named }
  }
}

const checkouts: Record<Checkout, string> = {
  updated: 'Checkout updated',
  current: 'Checkout current',
  dirty: 'Server checkout not updated (local changes)',
  other_branch: 'Server checkout not updated (on another branch)',
  diverged: 'Server checkout not updated (local commits)',
  filters: 'Server checkout not updated (Git filters)',
  off: 'Server checkout left as is',
  unavailable: 'Server checkout not updated',
}

/** After the merge: "Merged abc1234 · Checkout updated · Integration ✓". */
export function mergedLine(view: MergeView): { parts: Line[]; note?: string } | undefined {
  const m = view.merge
  if (m?.state !== 'merged') return
  const parts: Line[] = [{ state: 'done', label: 'Merged' + (m.sha ? ' ' + m.sha.slice(0, 7) : '') }]
  if (m.checkout) {
    const moved = m.checkout === 'updated' || m.checkout === 'current'
    parts.push(moved ? { label: checkouts[m.checkout] } : { state: 'warning', label: checkouts[m.checkout] })
  } else if (!m.note) {
    parts.push({ state: 'working', label: 'Updating checkout' })
  }
  const check = m.integration?.status
  if (check === 'passed') parts.push({ label: 'Integration ✓' })
  else if (check === 'failed') parts.push({ state: 'failed', label: 'Integration failed' })
  else if (check === 'queued' || check === 'running') parts.push({ state: 'working', label: 'Integration running' })
  else if (check === 'blocked' || check === 'cancelled') parts.push({ state: 'stopped', label: 'Integration stopped' })
  return { parts, note: m.note ?? undefined }
}

/** The merge in the compact chip beside the PR chip, or nothing. */
export function mergeChip(view: MergeView | null | undefined): Line | undefined {
  if (!view) return
  if (view.merge?.state === 'merged') return { state: 'done', label: 'Merged' }
  if (view.held) return { state: 'waiting', label: view.held }
  if (view.merge?.state === 'merging') return { state: 'working', label: 'Merging' }
  if (!view.grant) return
  if (view.wait === 'paused') return { state: 'waiting', label: 'Paused' }
  if (view.wait === 'approval' || view.wait === 'blocked') return { state: 'you', label: 'Approve on GitHub' }
  if (heldMerge(view)) return { state: 'you', label: 'Waits for you' }
  if (view.wait === 'head_moved') return { state: 'warning', label: 'Head changed' }
  return { state: 'waiting', label: 'Merge when ready' }
}

// `merge #N` or `/merge N`, alone on its line: the operator's own command,
// parsed exactly as the server parses it. Anything else is an Ask.
export function mergeCommand(text: string): number | undefined {
  const line = text.trim()
  if (!line || line.length > 64 || /[^\x20-\x7e]/.test(line)) return
  const match = /^(?:merge +#|\/merge +#?)([1-9]\d{0,8})[.!]?$/i.exec(line)
  return match ? Number(match[1]) : undefined
}
