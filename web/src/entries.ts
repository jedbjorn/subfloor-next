// A person's decisions and preferences on screen: what a receipt reads, the one control of
// four places, what an edit sends, the lists of a card's stream and the counts of the log.
// Everything here is told by the server's codes and references. Nothing reads a line.
import { reference, streamLabel } from './references.ts'
import type { Decision, EntryBrief, EntryLog, EntryMark, EntryReceipt, Preference, RetiredWhy } from './api'

export type Entry = Decision | Preference

export const markNames: Record<EntryMark, string> = { later: 'Later', one_case: 'One case', taken_back: 'Taken back' }
/** What a mark means for the entry, as agents are told it. */
export const markNotes: Record<EntryMark, string> = {
  later: 'Put off: planned for, not built now.',
  one_case: 'Read as for one case. It changes nothing else.',
  taken_back: 'Read as taken back. It is not applied.',
}

const count = (n: number, one: string, many = one + 's') => n + ' ' + (n === 1 ? one : many)
const quote = (text?: string | null) => '“' + (text ?? 'No longer available') + '”'
const and = (parts: string[]) => parts.length > 1 ? parts.slice(0, -1).join(', ') + ' and ' + parts.at(-1) : parts[0] ?? ''

/** "Decision #12", or for a preference, which has no number, its line. */
export function entryName(entry: Pick<EntryBrief, 'kind' | 'number' | 'body'>) {
  return entry.kind === 'decision' && entry.number ? 'Decision #' + entry.number : quote(entry.body)
}

// The receipt.

const actionNames: Record<EntryReceipt['action'], string> = {
  reworded: 'Reworded', combined: 'Combined', replaced: 'Replaced', repeat: 'Already recorded', widened: 'Widened',
  placed: 'Placed', related: 'Related', distilled: 'Distilled', left: 'Left a list', mark: 'Mark',
  retired: 'Retired', preference: 'Preference', moved: 'Moved', mark_lifted: 'Mark lifted',
}
const readAs: Record<EntryMark, string> = { one_case: 'for one case', later: 'put off', taken_back: 'taken back' }

function streamsOf(receipt: EntryReceipt) {
  return and(receipt.streams.map(stream => stream ? streamLabel(stream) : 'a stream that is gone'))
}

/** What was done, in plain words. `line` is the entry's current text where the words do not hold it. */
export function receiptReads(receipt: EntryReceipt): { reads: string; line?: string } {
  const line = receipt.entry?.body ?? 'No longer available'
  switch (receipt.action) {
    case 'reworded': return { reads: 'Reworded: ' + quote(line) + '. Was: ' + quote(receipt.others[0]?.body) + '.' }
    case 'combined': return { reads: 'Combined ' + and(receipt.others.map(o => quote(o.body))) + ' into ' + quote(line) }
    case 'replaced': return { reads: 'Replaced ' + quote(receipt.others[0]?.body) + ' with ' + quote(line) }
    case 'repeat': return { reads: 'Already recorded as ' + quote(line) }
    case 'widened': return { reads: 'Holds for the whole project', line }
    case 'placed': return { reads: 'Placed in ' + streamsOf(receipt), line }
    case 'related': return { reads: 'Holds for ' + streamsOf(receipt) + ' as well', line }
    case 'distilled': return {
      reads: 'Distilled ' + (receipt.entry?.number ? 'Decision #' + receipt.entry.number : 'a long record') +
        ' into ' + count(receipt.others.length, 'line'),
    }
    // A related mark that left: the decision stays in force in its own stream.
    case 'left': return {
      reads: 'Left ' + (receipt.streams.length ? 'the related decisions of ' + streamsOf(receipt) : 'the list') +
        ' at ' + (receipt.limit ?? 'the limit') + ': ' + quote(line),
    }
    case 'mark': return { reads: 'Read as ' + (receipt.mark ? readAs[receipt.mark] : 'marked') + ': ' + quote(line) + '. It replaces nothing.' }
    case 'retired': return { reads: 'Retired', line }
    case 'preference': return { reads: 'A preference now' + (receipt.entry?.global ? ', for all your projects' : ''), line }
    case 'moved': return { reads: 'Moved to ' + (receipt.streams.length ? streamsOf(receipt) : 'the whole project'), line }
    case 'mark_lifted': return { reads: 'No longer ' + (receipt.mark ? readAs[receipt.mark] : 'marked'), line }
  }
}

/** Each action has Edit, on the entries that stand for it now, and Undo until it is undone. */
export function receiptActions(receipt: EntryReceipt): { edit: EntryBrief[]; undo: 'Undo' | 'It stands' | null } {
  const edit = receipt.action === 'distilled' ? receipt.others : receipt.entry ? [receipt.entry] : []
  return { edit, undo: receipt.undone ? null : receipt.action === 'mark' ? 'It stands' : 'Undo' }
}

/** The closed line under a reply: "Decision updated" or "Preference updated", with a count when there are several.
    A clean-up says how many decisions its list held before and after. */
export function receiptsTitle(receipts: EntryReceipt[]) {
  const cleaned = receipts[0]?.clean_up
  if (cleaned) return 'Decisions cleaned up · ' + cleaned.before + ' → ' + cleaned.after
  const preferences = receipts.filter(r => r.entry?.kind === 'preference').length
  const decisions = receipts.length - preferences
  const part = (n: number, one: string) => n === 1 ? one + ' updated' : n + ' ' + one.toLowerCase() + 's updated'
  return [decisions && part(decisions, 'Decision'), preferences && part(preferences, 'Preference')].filter(Boolean).join(' · ')
}

/** The receipts that show under each reply, a list for each closed line: what the engine did, and each clean-up.
    One that is held shows once the person's next turn exists. */
export function receiptsByRun(receipts: EntryReceipt[]) {
  const found = new Map<string, EntryReceipt[][]>()
  for (const receipt of receipts) {
    if (!receipt.run_id) continue
    const lines = found.get(receipt.run_id) ?? []
    const line = lines.find(([first]) => first.clean_up?.id === receipt.clean_up?.id)
    if (line) line.push(receipt)
    else lines.push([receipt])
    found.set(receipt.run_id, lines)
  }
  return found
}

// The one control of four places.

/** `stream:<id>` or `project` for a decision, `preference` (this project) or `global` for a preference. */
export function placeOf(entry: Entry) {
  if (entry.kind === 'preference') return entry.global ? 'global' : 'preference'
  return entry.stream ? 'stream:' + entry.stream.id : 'project'
}

export function placeName(entry: Entry) {
  if (entry.kind === 'preference') return entry.global ? 'Preference · all my projects' : 'Preference · this project'
  return entry.stream ? streamLabel(entry.stream) : 'Whole project'
}

type Stream = { id: string; number: number; name: string; parent_id?: string | null }

/** The streams a decision can be placed in: this chat's stream first, the others by number. */
export function placeStreams<S extends Stream>(streams: S[], first?: string | null) {
  return [...streams].sort((a, b) => Number(b.id === first) - Number(a.id === first) || a.number - b.number)
}

export interface EntryForm {
  line: string
  place: string
  /** The other streams a stream decision holds for. */
  related: string[]
}

export function entryForm(entry: Entry): EntryForm {
  return {
    line: entry.body,
    place: placeOf(entry),
    related: entry.kind === 'decision' && entry.stream ? entry.related.map(stream => stream.id) : [],
  }
}

/** What an edit sends: only what the person changed. Nothing when nothing changed. */
export function entryEdit(entry: Entry, form: EntryForm, project: string, now = entry) {
  const edit: Record<string, unknown> = {}
  const line = form.line.trim()
  if (line !== entry.body) edit.body = line
  const preference = form.place === 'preference' || form.place === 'global'
  const stream = form.place.startsWith('stream:') ? form.place.slice(7) : null
  if (form.place !== placeOf(entry)) {
    if (preference !== (now.kind === 'preference')) edit.kind = preference ? 'preference' : 'decision'
    edit.place = form.place === 'global' ? 'global' : stream ? 'stream' : 'project'
    if (stream) edit.stream = stream
    if (form.place !== 'global') edit.project = project
  }
  if (stream) {
    const had = entry.kind === 'decision' && entry.stream ? entry.related.map(s => s.id) : []
    const relate = form.related.filter(id => id !== stream && !had.includes(id))
    const unrelate = had.filter(id => id !== stream && !form.related.includes(id))
    if (relate.length) edit.relate = relate
    if (unrelate.length) edit.unrelate = unrelate
  }
  return Object.keys(edit).length ? edit : null
}

// The lists of a card's stream.

/** A stream and every stream it was split from: what was decided for those holds for it. */
export function splitFrom(streams: Stream[], id: string) {
  const byId = new Map(streams.map(stream => [stream.id, stream]))
  const found = new Set<string>()
  for (let at = byId.get(id); at && !found.has(at.id); at = at.parent_id ? byId.get(at.parent_id) : undefined) found.add(at.id)
  return found
}

/** The decisions in force that hold for work in one stream: its own, and those of other streams related to it. */
export function streamLists(decisions: Decision[], streams: Stream[], stream: string) {
  const here = splitFrom(streams, stream)
  const current = decisions.filter(d => d.status === 'active')
  return {
    own: current.filter(d => d.stream && here.has(d.stream.id)),
    related: current.filter(d => d.stream && !here.has(d.stream.id) && d.related.some(s => here.has(s.id))),
  }
}

// Decisions.

/** A change to any of the person's entries or receipts changes this, so an open entry is read again. */
export function entriesMark(data?: { decisions: Decision[]; personal_preferences: Preference[]; entry_receipts: EntryReceipt[] }) {
  if (!data) return ''
  return [...data.decisions, ...data.personal_preferences].map(e => e.id + ':' + e.revision).join(',') + '|' +
    data.entry_receipts.map(r => r.id + (r.undone ? 'u' : '') + (r.run_id ?? '')).join(',')
}

const reasons: Record<string, string> = {
  off: 'Jev was off', no_key: 'No TypeSafe key', rejected: 'The TypeSafe key was refused', secret: 'A vault value was in the text',
  limited: 'Jev was at its limit', timeout: 'No answer in time', unavailable: 'Jev could not be reached',
  writer_unavailable: 'The research model could not be reached',
  invalid: 'An invalid answer', too_large: 'The request was too large', no_fit: 'A line did not fit in 280 characters',
  separate: 'It needs more lines than one pass writes', too_many: 'Too many entries to combine',
  too_long: 'It is too long to send', failed_twice: 'The lines failed their check twice',
  changed: 'It changed during the pass', interrupted: 'The pass was interrupted', undone: 'You undid its distilling',
}
/** Why something was left as it was. */
export function reasonName(code?: string | null) {
  return code ? reasons[code] ?? code.replaceAll('_', ' ') : 'No reason recorded'
}

const whys: Record<RetiredWhy, string> = {
  edited: 'Edited by you', retired: 'Retired by you', reworded: 'Reworded', combined: 'Combined', replaced: 'Replaced',
  repeat: 'Already recorded', distilled: 'Distilled', limit: 'Left the list at the limit', now_global: 'Now global', undone: 'Undone by you',
}
/** Why an entry is out of force. An older one has no reason recorded. */
export function retiredWhy(entry: Entry) {
  if (entry.retired_why) return whys[entry.retired_why]
  return entry.replaced_by || (entry.kind === 'decision' && entry.status === 'superseded') ? 'Replaced' : 'Retired'
}

export interface GoingRow { label: string; count: number; detail: string }

/** "How it is going": the counts of the person's own log, by what they tell. Rows that count nothing are left out. */
export function going(log: EntryLog): GoingRow[] {
  const sum = (rows: EntryLog['counts']) => rows.reduce((total, row) => total + row.count, 0)
  const by = (rows: EntryLog['counts'], key: 'action' | 'reason', name: (code: string) => string) => {
    const found = new Map<string, number>()
    for (const row of rows) if (row[key]) found.set(row[key]!, (found.get(row[key]!) ?? 0) + row.count)
    return [...found].map(([code, n]) => name(code) + ' ' + n).join(' · ')
  }
  const action = (code: string) => actionNames[code as EntryReceipt['action']] ?? code
  const of = (...events: string[]) => log.counts.filter(row => events.includes(row.event))
  const acted = of('action')
  // Within seven days of the engine's writing: the main number.
  const corrected = of('undone', 'edited', 'retired').filter(row => row.action && row.within)
  const refused = of('refused')
  const day = (event: string) => of(event).filter(row => !row.action && row.within === 'day')
  const since = log.long_waiting.since
  const rows: GoingRow[] = [
    { label: 'Changes the engine made', count: sum(acted), detail: by(acted, 'action', action) },
    { label: 'Of the engine’s changes, undone, edited or retired by you within a week', count: sum(corrected), detail: by(corrected, 'action', action) },
    { label: 'Left as it was', count: sum(refused), detail: by(refused, 'reason', reasonName) },
    { label: 'Marks you lifted', count: sum(of('mark_lifted')), detail: '' },
    { label: 'Kind or place changed by hand within a day of filing', count: sum(day('moved')), detail: '' },
    { label: 'Retired by hand within a day of filing', count: sum(day('retired')), detail: '' },
    { label: 'Related streams added by hand', count: sum(of('related_added')), detail: '' },
    { label: 'Related streams removed by hand', count: sum(of('related_removed')), detail: '' },
    { label: 'Long records tried again', count: sum(of('again')), detail: '' },
    { label: 'Long records that wait to be distilled', count: log.long_waiting.count, detail: since ? 'the oldest since ' + since.slice(0, 10) : '' },
  ]
  return rows.filter(row => row.count > 0)
}

/** A decision's heading: its number, and its line or a longer record's title. */
export function decisionLabel(decision: Pick<Decision, 'number' | 'title' | 'body' | 'memory'>) {
  return reference(decision.memory ? { number: decision.number, title: decision.body } : decision, 'Decision')
}
