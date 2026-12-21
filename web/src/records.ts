// What a turn's agent wrote to the project's records with its tool. The
// label is the record as written; the person opens it to check or undo.
import { reference } from './references.ts'

export type RecordKind = 'flag' | 'feature' | 'document' | 'decision'
export type RecordAction = 'opened' | 'added' | 'resolved' | 'moved' | 'created' | 'saved' | 'revised' |
  'published' | 'proposed'

export interface RecordWrite {
  kind: RecordKind
  id: string
  action: RecordAction
  number?: number | null
  title: string
  detail: string
  role: string
}

const verbs: Record<RecordAction, string> = {
  opened: 'Opened', added: 'Added to', resolved: 'Resolved', moved: 'Moved', created: 'Added',
  saved: 'Saved', revised: 'Revised', published: 'Published', proposed: 'Proposed',
}
const kinds: Record<RecordKind, string> = { flag: 'Flag', feature: 'Feature', document: 'Doc', decision: 'Decision' }

export function recordVerb(write: Pick<RecordWrite, 'action'>) {
  return verbs[write.action] ?? 'Changed'
}

export function recordLabel(write: Pick<RecordWrite, 'kind' | 'number' | 'title'>, specs: ReadonlySet<string> = new Set(),
  id = '') {
  const kind = write.kind === 'document' && specs.has(id) ? 'Spec' : kinds[write.kind] ?? 'Record'
  return reference(write, kind)
}

// Moves say where from; a proposal says it is not yet a rule.
export function recordNote(write: Pick<RecordWrite, 'action' | 'detail'>) {
  if (write.action === 'moved' && write.detail) return write.detail.replaceAll('_', ' ')
  if (write.action === 'proposed') return 'awaits an admin'
  return ''
}
