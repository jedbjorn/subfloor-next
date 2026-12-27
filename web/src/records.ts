// What a turn's agent wrote to the project's records with its tool. The
// label is the record as written; the person opens it to check or undo.
import { reference, type ItemRef } from './references.ts'
import type { ReviewLink } from './decisionReview.ts'

export type RecordKind = 'flag' | 'feature' | 'document' | 'decision' | 'rule'
export type RecordAction = 'opened' | 'added' | 'resolved' | 'moved' | 'edited' | 'created' | 'saved' | 'revised' |
  'published' | 'proposed' | 'noted' | 'asked' | 'same' | 'reported' | 'reopened'

/** Where a decision goes, or would go once it is accepted. */
export interface DecisionFiling {
  /** Every decision it replaces. */
  replaces?: ItemRef[]
  features?: ItemRef[]
  /** Put off, or intended for a later version. */
  later?: boolean
}

/** A decision a shell submitted, as it stands now. */
export interface DecisionSubmission extends DecisionFiling {
  status: 'active' | 'proposed' | 'superseded' | 'obsolete'
  outcome: 'noted' | 'asked'
  ended?: 'accepted' | 'reworded' | 'moved' | 'refused' | 'noted' | 'undone' | 'overtaken'
  /** The person's own words that settled it. */
  words?: string
  /** Compare the proposal with these decisions before publishing. */
  review?: ReviewLink[]
  /** Waits for a tap. */
  waiting?: true
  can_undo?: true
  body?: string
  stream?: string
  /** Percentages, for the details only: a lasting decision, and all of it right. */
  lasting?: number
  score?: number
  /** Why it has no percentages. */
  unjudged?: string
}

export interface RecordWrite {
  result_id?: string
  kind: RecordKind
  id: string
  action: RecordAction
  number?: number | null
  title: string
  detail: string
  role: string
  decision?: DecisionSubmission
}

const verbs: Record<RecordAction, string> = {
  opened: 'Opened', added: 'Added to', resolved: 'Resolved', moved: 'Moved', edited: 'Changed', created: 'Added',
  saved: 'Saved', revised: 'Revised', published: 'Published', proposed: 'Proposed',
  noted: 'Noted', asked: 'Your call', same: 'Already decided', reported: 'Reported', reopened: 'Reopened',
}
const kinds: Record<RecordKind, string> = { flag: 'Flag', feature: 'Feature', document: 'Doc', decision: 'Decision', rule: 'Project rule' }

const endings: Partial<Record<NonNullable<DecisionSubmission['ended']>, string>> = {
  accepted: 'Accepted', moved: 'Accepted', refused: 'Dismissed', undone: 'Undone', reworded: 'Reworded', overtaken: 'Replaced',
}

/** What became of a submitted decision, once someone answered. */
export function decisionEnd(decision?: DecisionSubmission) {
  if (decision?.outcome === 'noted' && decision.ended !== 'undone') return ''
  return (decision?.ended && endings[decision.ended]) ?? ''
}

export function recordVerb(write: Pick<RecordWrite, 'action' | 'decision'>) {
  return decisionEnd(write.decision) || (verbs[write.action] ?? 'Changed')
}

export function recordLabel(write: Pick<RecordWrite, 'kind' | 'number' | 'title'>, specs: ReadonlySet<string> = new Set(),
  id = '') {
  if (write.kind === 'rule') return kinds.rule + ' · ' + write.title
  const kind = write.kind === 'document' && specs.has(id) ? 'Spec' : kinds[write.kind] ?? 'Record'
  return reference(write, kind)
}

// Moves say where from; a proposal says it is not yet a rule.
export function recordNote(write: Pick<RecordWrite, 'action' | 'detail' | 'decision'>) {
  if ((write.action === 'moved' || write.action === 'edited' || write.action === 'reported') && write.detail) return write.detail.replaceAll('_', ' ')
  // The filing under it names what it replaced.
  if (write.action === 'noted' && !decisionEnd(write.decision)) return write.decision?.can_undo && write.decision.replaces ? '' : write.detail
  if (write.action === 'proposed' && !decisionEnd(write.decision)) return 'awaits an admin'
  return ''
}

/** Why the host asked, in the details of a decision. Percentages show nowhere else. */
export function decisionDetails(d: DecisionSubmission) {
  if (d.score !== undefined) return `Jev: ${d.lasting}% a lasting decision, ${d.score}% that all of it is right.`
  return unjudgedReason(d.unjudged)
}

export function unjudgedReason(reason?: string) {
  const reasons: Record<string, string> = {
    off: 'Jev is off.', unquoted: 'Submitted without your words.', no_key: 'Jev has no key.', rejected: 'TypeSafe refused the key.',
    secret: 'It held a secret, so nothing was sent to Jev.', limited: 'Jev was busy.', timeout: 'Jev took too long.',
    unavailable: 'Jev did not answer.',
  }
  return reasons[reason ?? ''] ?? ''
}
