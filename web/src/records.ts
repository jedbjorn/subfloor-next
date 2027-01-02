// A turn lists changed records by number and title. A recorded decision or
// preference shows one short line, so the text stays in Decisions.
import { reference } from './references.ts'

export type RecordKind = 'flag' | 'feature' | 'document' | 'decision' | 'preference' | 'rule'
export type RecordAction = 'opened' | 'added' | 'resolved' | 'moved' | 'edited' | 'created' | 'saved' | 'revised' |
  'published' | 'proposed' | 'noted' | 'reported' | 'reopened'

export interface RecordWrite {
  result_id?: string
  kind: RecordKind
  id: string
  action: RecordAction
  number?: number | null
  title: string
  detail: string
  role: string
}

const verbs: Record<RecordAction, string> = {
  opened: 'Opened', added: 'Added to', resolved: 'Resolved', moved: 'Moved', edited: 'Changed', created: 'Added',
  saved: 'Saved', revised: 'Revised', published: 'Published', proposed: 'Proposed',
  noted: 'Noted', reported: 'Reported', reopened: 'Reopened',
}
const kinds: Record<RecordKind, string> = { flag: 'Flag', feature: 'Feature', document: 'Doc', decision: 'Decision', preference: 'Preference', rule: 'Project rule' }

export function recordVerb(write: Pick<RecordWrite, 'action'>) {
  return verbs[write.action] ?? 'Changed'
}

// The line the server named when it recorded the entry: "Decision recorded",
// "Project preference recorded" or "Global preference recorded".
export function memoryReceipt(write: Pick<RecordWrite, 'kind' | 'title'>) {
  return write.kind === 'decision' || write.kind === 'preference' ? write.title : ''
}

export function recordLabel(write: Pick<RecordWrite, 'kind' | 'number' | 'title'>, specs: ReadonlySet<string> = new Set(),
  id = '') {
  if (write.kind === 'rule') return kinds.rule + ' · ' + write.title
  const kind = write.kind === 'document' && specs.has(id) ? 'Spec' : kinds[write.kind] ?? 'Record'
  return reference(write, kind)
}

// Moves say where from; a proposal says it is not yet a rule.
export function recordNote(write: Pick<RecordWrite, 'action' | 'detail'>) {
  if ((write.action === 'moved' || write.action === 'edited' || write.action === 'reported') && write.detail) return write.detail.replaceAll('_', ' ')
  if (write.action === 'proposed') return 'awaits a project admin'
  return ''
}
