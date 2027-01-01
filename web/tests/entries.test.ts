import { test } from 'node:test'
import assert from 'node:assert/strict'
import { entriesMark, entryEdit, entryForm, going, placeOf, placeStreams, reasonName, receiptActions, receiptReads, receiptsByRun,
  receiptsTitle, retiredWhy, splitFrom, streamLists } from '../src/entries.ts'
import type { Decision, EntryBrief, EntryLog, EntryReceipt, Preference } from '../src/api.ts'

// Payloads in the shape the server returns: `receipts`, `DECISION`, `PREFERENCE` and `own_log`
// in src/decisions/store.rs.
const billing = { id: 's1', number: 5, name: 'Screens and chat' }
const agents = { id: 's2', number: 2, name: 'Agents and sprints' }
const brief = (id: string, body: string, more: Partial<EntryBrief> = {}): EntryBrief =>
  ({ id, kind: 'decision', body, current: true, revision: 2, number: 7, global: false, stream: null, ...more })
const receipt = (action: EntryReceipt['action'], entry: EntryBrief, more: Partial<EntryReceipt> = {}): EntryReceipt => ({
  id: 'r-' + action, action, at: '2026-12-30T10:00:00Z', undone: false, held: false, project_id: 'p',
  conversation_id: 'c', run_id: 'run', entry, others: [], streams: [], mark: null, limit: null, clean_up: null, ...more,
})
const decision = (id: string, more: Partial<Decision> = {}): Decision => ({
  id, kind: 'decision', number: 3, title: 'Prices in euros', body: 'Prices in euros', project_id: 'p', status: 'active',
  memory: true, later: false, mark: null, by_hand: false, revision: 4, created_at: '2026-12-30T09:00:00Z', stream_id: null,
  supersedes: null, mine: true, author: null, features: [], stream: null, made_on: null,
  related: [], retired_why: null, retired_at: null, replaced_by: null, distil: null, distil_why: null,
  distilled_from: null, distilled_into: [], ...more,
})
const preference = (id: string, more: Partial<Preference> = {}): Preference => ({
  id, kind: 'preference', body: 'Answer briefly.', project_id: 'p', global: false, status: 'active', mark: null,
  by_hand: false, revision: 1, created_at: '2026-12-30T09:00:00Z', retired_why: null, retired_at: null, replaced_by: null, ...more,
})

test('each engine action reads as the receipt table says, with Edit and Undo', () => {
  const now = brief('new', 'Prices in euros, with two decimals')
  const old = brief('old', 'Prices in euros, without decimals', { current: false })
  const said = brief('said', 'Show prices with two decimals', { current: false })
  const cases: [EntryReceipt, string, string | undefined][] = [
    [receipt('reworded', now, { others: [old] }),
      'Reworded: “Prices in euros, with two decimals”. Was: “Prices in euros, without decimals”.', undefined],
    [receipt('combined', now, { others: [old, said] }),
      'Combined “Prices in euros, without decimals” and “Show prices with two decimals” into “Prices in euros, with two decimals”', undefined],
    [receipt('replaced', now, { others: [old] }),
      'Replaced “Prices in euros, without decimals” with “Prices in euros, with two decimals”', undefined],
    [receipt('repeat', old, { others: [said] }), 'Already recorded as “Prices in euros, without decimals”', undefined],
    [receipt('widened', now, { streams: [billing] }), 'Holds for the whole project', now.body],
    [receipt('placed', now, { streams: [billing] }), 'Placed in Stream #5 · Screens and chat', now.body],
    [receipt('related', now, { streams: [agents] }), 'Holds for Stream #2 · Agents and sprints as well', now.body],
    [receipt('left', old, { limit: 20 }), 'Left the list at 20: “Prices in euros, without decimals”', undefined],
    [receipt('mark', now, { mark: 'one_case' }), 'Read as for one case: “Prices in euros, with two decimals”. It replaces nothing.', undefined],
    [receipt('mark', now, { mark: 'later' }), 'Read as put off: “Prices in euros, with two decimals”. It replaces nothing.', undefined],
    [receipt('mark', now, { mark: 'taken_back' }), 'Read as taken back: “Prices in euros, with two decimals”. It replaces nothing.', undefined],
  ]
  for (const [r, reads, line] of cases) {
    assert.deepEqual(receiptReads(r), line === undefined ? { reads } : { reads, line }, r.action)
    const actions = receiptActions(r)
    // Edit opens the entry that stands for the action now, and Undo is offered until it is used.
    assert.deepEqual(actions.edit.map(e => e.id), [r.entry!.id], r.action)
    assert.equal(actions.undo, r.action === 'mark' ? 'It stands' : 'Undo', r.action)
    assert.equal(receiptActions({ ...r, undone: true }).undo, null, r.action)
  }
  assert.deepEqual(new Set(cases.map(([r]) => r.action)).size, 9)
})

test('a distilled record names its lines, each with Edit, and a related mark that left names its stream', () => {
  const record = brief('record', 'A long record', { number: 128, current: false })
  const lines = [1, 2, 3, 4].map(n => brief('line' + n, 'Line ' + n, { number: 200 + n, stream: n === 1 ? billing : null }))
  const distilled = receipt('distilled', record, { others: lines })
  assert.deepEqual(receiptReads(distilled), { reads: 'Distilled Decision #128 into 4 lines' })
  assert.deepEqual(receiptActions(distilled), { edit: lines, undo: 'Undo' })
  assert.equal(receiptReads(receipt('distilled', record, { others: lines.slice(0, 1) })).reads, 'Distilled Decision #128 into 1 line')
  assert.equal(receiptReads(receipt('left', lines[0], { limit: 20, streams: [agents] })).reads,
    'Left the related decisions of Stream #2 · Agents and sprints at 20: “Line 1”')
  // Several streams at once, and one that is gone since.
  assert.equal(receiptReads(receipt('related', lines[0], { streams: [agents, billing, null] })).reads,
    'Holds for Stream #2 · Agents and sprints, Stream #5 · Screens and chat and a stream that is gone as well')
  // An entry that no longer exists leaves the receipt readable.
  assert.deepEqual(receiptReads(receipt('repeat', null as unknown as EntryBrief)), { reads: 'Already recorded as “No longer available”' })
  assert.deepEqual(receiptActions(receipt('repeat', null as unknown as EntryBrief)).edit, [])
})

test('the closed line names the kind with a count, and each receipt shows under its reply', () => {
  const one = receipt('reworded', brief('a', 'A'))
  const pref = receipt('mark', brief('b', 'B', { kind: 'preference', number: null }), { id: 'r2', run_id: 'later' })
  assert.equal(receiptsTitle([one]), 'Decision updated')
  assert.equal(receiptsTitle([pref]), 'Preference updated')
  assert.equal(receiptsTitle([one, { ...one, id: 'r3' }, pref]), '2 decisions updated · Preference updated')
  // A held receipt has no reply until the person's next turn exists.
  const held = { ...one, id: 'r4', held: true, run_id: null }
  const byRun = receiptsByRun([one, pref, held])
  assert.deepEqual([...byRun.keys()], ['run', 'later'])
  assert.deepEqual(byRun.get('run'), [[one]])
})

test('a clean-up is one line of its own, with each change in it', () => {
  const clean_up = { id: 'u', before: 14, after: 9 }
  const of = (action: EntryReceipt['action'], more: Partial<EntryReceipt> = {}) => receipt(action, brief('a', 'Prices in euros'), { clean_up, ...more })
  const engine = receipt('reworded', brief('b', 'B'))
  const all = [of('retired'), engine, of('moved')]
  const lines = receiptsByRun(all).get('run')!
  assert.deepEqual(lines, [[all[0], all[2]], [engine]])
  assert.deepEqual(lines.map(receiptsTitle), ['Decisions cleaned up · 14 → 9', 'Decision updated'])
  const line = 'Prices in euros'
  assert.deepEqual(receiptReads(of('retired')), { reads: 'Retired', line })
  assert.deepEqual(receiptReads(of('moved')), { reads: 'Moved to the whole project', line })
  assert.deepEqual(receiptReads(of('moved', { streams: [agents] })), { reads: 'Moved to Stream #2 · Agents and sprints', line })
  assert.deepEqual(receiptReads(of('mark_lifted', { mark: 'later' })), { reads: 'No longer put off', line })
  const preference = (global: boolean) => of('preference', { entry: brief('p', line, { kind: 'preference', number: null, global }) })
  assert.deepEqual(receiptReads(preference(false)), { reads: 'A preference now', line })
  assert.deepEqual(receiptReads(preference(true)), { reads: 'A preference now, for all your projects', line })
  assert.equal(receiptActions(of('retired')).undo, 'Undo')
})

test('one control holds the four places, and an edit sends only what changed', () => {
  const mine = decision('d', { stream: billing, related: [{ ...agents, by: 'engine' }] })
  assert.equal(placeOf(mine), 'stream:s1')
  assert.equal(placeOf(decision('d')), 'project')
  assert.equal(placeOf(preference('p')), 'preference')
  assert.equal(placeOf(preference('p', { global: true, project_id: null })), 'global')
  const form = entryForm(mine)
  assert.deepEqual(form, { line: 'Prices in euros', place: 'stream:s1', related: ['s2'] })
  assert.equal(entryEdit(mine, form, 'p'), null)
  assert.equal(entryEdit(mine, { ...form, line: ' Prices in euros ' }, 'p'), null)
  assert.deepEqual(entryEdit(mine, { ...form, line: 'Prices in euros, always' }, 'p'), { body: 'Prices in euros, always' })
  // A decision to a global preference is one step.
  assert.deepEqual(entryEdit(mine, { ...form, place: 'global' }, 'p'), { kind: 'preference', place: 'global' })
  assert.deepEqual(entryEdit(mine, { ...form, place: 'preference' }, 'p'), { kind: 'preference', place: 'project', project: 'p' })
  assert.deepEqual(entryEdit(mine, { ...form, place: 'project' }, 'p'), { place: 'project', project: 'p' })
  // To another stream: it is no longer related to its own, and what it had stays unless unticked.
  assert.deepEqual(entryEdit(mine, { ...form, place: 'stream:s2' }, 'p'), { place: 'stream', stream: 's2', project: 'p' })
  assert.deepEqual(entryEdit(mine, { ...form, related: ['s3'] }, 'p'), { relate: ['s3'], unrelate: ['s2'] })
  // A global preference back to a decision of this project, in a stream and related at once.
  const everywhere = preference('p', { global: true, project_id: null })
  assert.deepEqual(entryEdit(everywhere, { line: 'Answer briefly.', place: 'stream:s1', related: ['s2', 's1'] }, 'p'),
    { kind: 'decision', place: 'stream', stream: 's1', project: 'p', relate: ['s2'] })
  assert.deepEqual(entryEdit(everywhere, { line: 'Answer briefly.', place: 'preference', related: [] }, 'p'),
    { place: 'project', project: 'p' })
  // Moved elsewhere while it was being reworded: only the words go, and a later move is from where it is now.
  const moved = decision('d', { stream: agents, related: [] })
  assert.deepEqual(entryEdit(mine, { ...form, line: 'Prices in euros, always' }, 'p', moved), { body: 'Prices in euros, always' })
  const preferred = preference('d', { global: false, project_id: 'p' })
  assert.deepEqual(entryEdit(mine, { ...form, place: 'project' }, 'p', preferred), { kind: 'decision', place: 'project', project: 'p' })
  // This chat's stream first, the others by number.
  const streams = [{ ...billing, parent_id: null }, { ...agents, parent_id: null }, { id: 's3', number: 1, name: 'Billing', parent_id: null }]
  assert.deepEqual(placeStreams(streams, 's1').map(s => s.id), ['s1', 's3', 's2'])
  assert.deepEqual(placeStreams(streams).map(s => s.id), ['s3', 's2', 's1'])
})

test('a card shows the decisions of its stream and the related ones, also from a stream it was split from', () => {
  const streams = [{ id: 'a', number: 1, name: 'A', parent_id: null }, { id: 'a1', number: 3, name: 'A one', parent_id: 'a' },
    { id: 'b', number: 2, name: 'B', parent_id: null }]
  const ref = (id: string) => ({ id, number: streams.find(s => s.id === id)!.number, name: id })
  const own = decision('own', { stream: ref('a1') })
  const parent = decision('parent', { stream: ref('a'), mine: false, author: 'ada' })
  const related = decision('related', { stream: ref('b'), related: [{ ...ref('a'), by: 'engine' }] })
  const other = decision('other', { stream: ref('b') })
  const whole = decision('whole')
  const retired = decision('retired', { stream: ref('a1'), status: 'obsolete' })
  const all = [own, parent, related, other, whole, retired]
  assert.deepEqual([...splitFrom(streams, 'a1')], ['a1', 'a'])
  assert.deepEqual(streamLists(all, streams, 'a1'), { own: [own, parent], related: [related] })
  assert.deepEqual(streamLists(all, streams, 'a'), { own: [parent], related: [related] })
  // A decision is not related to a stream it belongs to, and the other stream sees neither list.
  assert.deepEqual(streamLists(all, streams, 'b'), { own: [related, other], related: [] })
})

test('How it is going counts what the log payload holds', () => {
  const log: EntryLog = {
    counts: [
      { event: 'action', action: 'reworded', reason: null, within: null, count: 3 },
      { event: 'action', action: 'left', reason: null, within: null, count: 2 },
      { event: 'undone', action: 'reworded', reason: null, within: 'day', count: 1 },
      { event: 'undone', action: 'left', reason: null, within: null, count: 4 },
      { event: 'edited', action: 'combined', reason: null, within: 'week', count: 2 },
      { event: 'edited', action: null, reason: null, within: 'day', count: 9 },
      { event: 'retired', action: 'reworded', reason: null, within: 'week', count: 1 },
      { event: 'retired', action: null, reason: null, within: 'day', count: 2 },
      { event: 'retired', action: null, reason: null, within: null, count: 6 },
      { event: 'refused', action: 'distilled', reason: 'separate', within: null, count: 2 },
      { event: 'refused', action: 'combined', reason: 'changed', within: null, count: 1 },
      { event: 'moved', action: null, reason: null, within: 'day', count: 5 },
      { event: 'moved', action: null, reason: null, within: 'week', count: 7 },
      { event: 'mark_lifted', action: 'mark', reason: null, within: 'day', count: 1 },
      { event: 'related_added', action: null, reason: null, within: null, count: 2 },
      { event: 'related_removed', action: 'related', reason: null, within: 'day', count: 3 },
      { event: 'again', action: 'distilled', reason: null, within: null, count: 1 },
      { event: 'judged', action: null, reason: null, within: null, count: 40 },
    ],
    long_waiting: { count: 12, since: '2026-12-01T08:00:00Z' },
  }
  assert.deepEqual(going(log), [
    { label: 'Changes the engine made', count: 5, detail: 'Reworded 3 · Left a list 2' },
    { label: 'Of the engine’s changes, undone, edited or retired by you within a week', count: 4, detail: 'Reworded 2 · Combined 2' },
    { label: 'Left as it was', count: 3, detail: 'It needs more lines than one pass writes 2 · It changed during the pass 1' },
    { label: 'Marks you lifted', count: 1, detail: '' },
    { label: 'Kind or place changed by hand within a day of filing', count: 5, detail: '' },
    { label: 'Retired by hand within a day of filing', count: 2, detail: '' },
    { label: 'Related streams added by hand', count: 2, detail: '' },
    { label: 'Related streams removed by hand', count: 3, detail: '' },
    { label: 'Long records tried again', count: 1, detail: '' },
    { label: 'Long records that wait to be distilled', count: 12, detail: 'the oldest since 2026-12-01' },
  ])
  assert.deepEqual(going({ counts: [], long_waiting: { count: 0, since: null } }), [])
  // Which model could not be reached. `unavailable` is also what older entries have.
  assert.equal(reasonName('writer_unavailable'), 'The research model could not be reached')
  assert.equal(reasonName('unavailable'), 'Jev could not be reached')
})

test('an open entry is read again when an entry or a receipt changes, and a retired one says why', () => {
  const data = { decisions: [decision('d')], personal_preferences: [preference('p')], entry_receipts: [receipt('mark', brief('d', 'x'))] }
  const before = entriesMark(data)
  assert.equal(entriesMark({ ...data }), before)
  assert.notEqual(entriesMark({ ...data, decisions: [decision('d', { revision: 5 })] }), before)
  assert.notEqual(entriesMark({ ...data, personal_preferences: [] }), before)
  assert.notEqual(entriesMark({ ...data, entry_receipts: [{ ...data.entry_receipts[0], undone: true }] }), before)
  assert.equal(entriesMark(undefined), '')
  assert.equal(retiredWhy(decision('d', { status: 'superseded', retired_why: 'combined' })), 'Combined')
  assert.equal(retiredWhy(preference('p', { status: 'retired', retired_why: 'now_global' })), 'Now global')
  // Records retired before reasons were kept.
  assert.equal(retiredWhy(decision('d', { status: 'superseded' })), 'Replaced')
  assert.equal(retiredWhy(decision('d', { status: 'obsolete' })), 'Retired')
})
