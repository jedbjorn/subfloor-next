import { test } from 'node:test'
import assert from 'node:assert/strict'
import { groupByStream, groupLabel, labelled, several, unassigned } from '../src/streamGroups.ts'

const streams = [
  { id: 'search', number: 2, name: 'Search' },
  { id: 'reports', number: 10, name: 'Reports' },
  { id: 'billing', number: 1, name: 'Billing' },
]
const card = (title: string, stream: string | null | string[]) => ({ title, stream })
const read = (cards: ReturnType<typeof card>[]) => groupByStream(cards, streams, c => c.stream)
  .map(group => [groupLabel(group), ...group.items.map(c => c.title)])

test('streams come in number order and a card keeps its place inside its stream', () => {
  assert.deepEqual(read([
    card('Saved views', 'search'), card('Loose end', null), card('Monthly summary', 'reports'),
    card('Refunds', 'billing'), card('Search by date', 'search'), card('Invoices', 'billing'),
  ]), [
    ['Stream #1 · Billing', 'Refunds', 'Invoices'],
    ['Stream #2 · Search', 'Saved views', 'Search by date'],
    ['Stream #10 · Reports', 'Monthly summary'],
    ['Unassigned', 'Loose end'],
  ])
  assert.deepEqual(read([]), [])
})

test('a record across streams is listed once, after the streams and before work with none', () => {
  const groups = groupByStream([
    card('Nobody', []), card('Both', ['search', 'billing']), card('Twice the same', ['search', 'search']),
    card('A stream that is gone', 'removed'), card('One real, one gone', ['billing', 'removed']),
  ], streams, c => c.stream)
  assert.deepEqual(groups.map(group => [group.key, group.stream?.name, group.items.map(c => c.title)]), [
    ['billing', 'Billing', ['One real, one gone']],
    ['search', 'Search', ['Twice the same']],
    [several, undefined, ['Both']],
    [unassigned, undefined, ['Nobody', 'A stream that is gone']],
  ])
  assert.equal(groupLabel(groups[2]), 'Several streams')
})

test('a single group has a label only when the page does not already name it', () => {
  const only = (stream: string | null | string[]) => groupByStream([card('One', stream)], streams, c => c.stream)
  assert.equal(labelled([]), false)
  assert.equal(labelled(only(null)), false)
  assert.equal(labelled(only(null), unassigned), false)
  assert.equal(labelled(only('search')), true)
  assert.equal(labelled(only('search'), 'search'), false)
  // A parent stream is chosen and every card sits in one of its children.
  assert.equal(labelled(only('search'), 'billing'), true)
  assert.equal(labelled(only(['search', 'billing'])), true)
  assert.equal(labelled(groupByStream([card('One', 'search'), card('Two', null)], streams, c => c.stream), 'search'), true)
})
