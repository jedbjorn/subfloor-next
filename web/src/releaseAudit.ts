// The audit after a public release, as the server tells it. A value it found
// is never in here: only its places and its kind.
import type { StatusState } from './lib/ui'

export type Audit = {
  id: string
  /** None for one started by hand. */
  release: string | null
  status: 'waiting' | 'running' | 'done' | 'failed' | 'stopped'
  step: 'collect' | 'read'
  portion: number; portions: number
  problem: string | null
  found: number; at: number
  /** One of its findings still waits for an admin. */
  open: boolean
  /** When it goes on by itself. */
  retry: number | null
  stopping: boolean
  can: { stop: boolean; again: boolean }
}
export type Audits = { list: Audit[]; ready: boolean }

export type Leak = {
  id: string; project_id: string; project_name: string
  kind: string; group: 'key' | 'address' | 'person' | 'attribution'
  vault: boolean
  /** The vault entry's name, for its holder alone. */
  entry: string | null
  places: { place: string; line: number | null; link: string | null; commit: string | null }[]
  /** How many places there are; the newest twenty are in `places`. */
  count: number
  why: string | null
  harmless: boolean
  status: 'open' | 'done' | 'not_leak'
  settled_by: string | null
  rotated: boolean
  in_commit: boolean
  can_settle: boolean
  at: number
}
export type AuditReport = Audit & {
  read: {
    commits?: number; texts?: number; files?: number; images?: number
    full_parts?: number; images_read?: number; value_parts?: number; values_read?: number
  }
  skipped: Record<string, { count: number; names: string[] }>
  models: { name: string; from: number; to: number }[]
  findings: Leak[]
}

export const auditStates: Record<Audit['status'], StatusState> = {
  waiting: 'waiting', running: 'working', done: 'done', failed: 'failed', stopped: 'stopped',
}

const plural = (n: number, one: string, many = one + 's') => n + ' ' + (n === 1 ? one : many)

/** Where it stands, in one line. `clock` words the time it goes on. */
export function auditLine(audit: Audit, clock: (ms: number) => string) {
  const found = audit.found ? plural(audit.found, 'finding') : ''
  const open = audit.status === 'waiting' || audit.status === 'running'
  const stand = audit.stopping ? 'stopping'
    : audit.status === 'done' ? found || 'nothing found'
    : audit.status === 'failed' || audit.status === 'stopped' ? audit.status
    : audit.status === 'waiting' ? 'waiting'
    : audit.step === 'collect' ? 'collecting what is public'
    : 'reading, ' + Math.min(audit.portion + 1, audit.portions) + ' of ' + audit.portions
  return ['Audit: ' + stand, audit.status !== 'done' && found, audit.problem,
    open && audit.retry && 'Goes on at ' + clock(audit.retry)].filter(Boolean).join(' · ')
}

export function auditRead({ read }: Pick<AuditReport, 'read'>) {
  const checked = [plural(read.commits ?? 0, 'commit'), plural(read.texts ?? 0, 'text'),
    plural(read.files ?? 0, 'file')].join(', ')
  if (read.full_parts === undefined) return 'Material collected: ' + checked + ', ' + plural(read.images ?? 0, 'image')
  const full = 'Read in full: ' + plural(read.full_parts, 'part') + '.'
  const images = read.images_read ? ' Looked at ' + plural(read.images_read, 'image') + '.' : ''
  const values = read.value_parts
    ? ' Value list (addresses, hosts, accounts and keys): ' + (read.values_read ?? 0) + ' of ' + plural(read.value_parts, 'part') + ' read.'
    : ''
  return full + ' Fixed checks covered ' + checked + '.' + values + images
}

/** "Claude Code sonnet" for one model, with its portions when there were more. */
export function auditModels({ models }: Pick<AuditReport, 'models'>) {
  if (new Set(models.map(m => m.name)).size < 2) return models[0]?.name ?? ''
  return models.map(m => m.name + ' (' + (m.from === m.to ? m.from : m.from + '–' + m.to) + ')').join(', ')
}

const reasons: Record<string, string> = {
  'over 1 MB': 'Over 1 MB', 'lock file': 'Lock files', minified: 'Minified', binary: 'Binary',
  'full reading limit': 'Text blocks beyond the full-reading limit', 'picture limit': 'Images beyond the 40-image limit',
  'large picture': 'Large images', 'unseen pictures': 'Images left unopened',
}
/** What the model did not get, a line for each reason. */
export function auditSkipped({ skipped }: Pick<AuditReport, 'skipped'>) {
  return Object.entries(skipped).map(([why, { count, names }]) => {
    if (why === 'older release files') return 'Older release files left unopened · ' + names.join(', ')
    if (why === 'unjudged hosts') return count + ' more ' + (count === 1 ? 'host was' : 'hosts were') + ' not judged'
    if (why === 'unjudged values') return count + ' more ' + (count === 1 ? 'value was' : 'values were') + ' not judged'
    return [reasons[why] ?? why, count, names.length && names.join(', ') + (count > names.length ? ' and ' + (count - names.length) + ' more' : '')]
      .filter(Boolean).join(' · ')
  })
}

export function leakTitle(leak: Pick<Leak, 'kind' | 'vault' | 'entry'>) {
  if (leak.vault) return 'Vault value' + (leak.entry ? ' · ' + leak.entry : '')
  return leak.kind[0].toUpperCase() + leak.kind.slice(1)
}

export function leakSettled(leak: Pick<Leak, 'status' | 'rotated' | 'settled_by'>) {
  if (leak.rotated) return 'Rotated'
  return (leak.status === 'done' ? 'Done' : 'Not a leak') + (leak.settled_by ? ' · ' + leak.settled_by : '')
}

const advice: Record<Leak['group'], string> = {
  key: 'Replace it at its provider first, then here. Deleting it on GitHub does not help.',
  address: 'Check that it can’t be reached from outside. Then correct the file.',
  person: 'Correct the file or edit the text. For an edited comment, delete the old version from its history too.',
  attribution: 'Correct it in later commits. Older ones stay unless you have the history rewritten.',
}
/** What to do about it: fixed words, never the model's. */
export function leakAdvice(leak: Pick<Leak, 'group' | 'in_commit'>) {
  const old = 'The old commit stays public. Rewriting history breaks copies and open pull requests: only when you say so. '
    + 'Pull requests and caches keep it even then: ask GitHub Support to remove it.'
  return leak.in_commit ? [advice[leak.group], old] : [advice[leak.group]]
}
