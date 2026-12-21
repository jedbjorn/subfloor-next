import { test } from 'node:test'
import assert from 'node:assert/strict'
import { matchingStreams, streamChoices } from '../src/streamChoices.ts'

const stream = (name: string, purpose: string) => ({ id: name, number: 1, name, purpose, parent_id: null })
const card = (title: string, stream_id = 'Core Platform') => ({
  id: title, number: 1, decision_refs: [], stream_id, title, status: 'next' as const, updated_at: '', revision: 1,
  summary: '', criteria: '', blockers: [], decisions: [],
})
const streams = [
  stream('Core Platform', 'Add features to the application'),
  stream('Model routing', 'Choose a provider for fallback and quota limits'),
  stream('Docs', 'Markdown editing'),
]

test('a specific purpose outranks an incidental example in a larger stream', () => {
  const many = Array.from({ length: 100 }, (_, i) => card('Fallback ' + i))
  const options = streamChoices(streams, [...many, card('Usage chart', 'Model routing')])
  assert.deepEqual(options[0].cards.map(f => f.title), ['Fallback 0', 'Fallback 1'])
  assert.deepEqual(matchingStreams(options, 'Fallback at 90% usage', '').map(s => s.name),
    ['Model routing', 'Core Platform'])
  assert.equal(matchingStreams(options, '', 'Add a Markdown preview')[0].name, 'Docs')
  assert.deepEqual(matchingStreams(options, 'Add a new feature for billing', ''), [])
})

test('examples exclude the edited card and retired work, with empty and Unicode matches', () => {
  const options = streamChoices(streams, [
    card('Invoices'), { ...card('Discounts'), status: 'retired' }, card('Reçus'),
  ], 'Invoices')
  assert.deepEqual(options[0].cards.map(f => f.title), ['Reçus'])
  assert.deepEqual(matchingStreams(options, 'Invoices and discounts', ''), [])
  assert.equal(matchingStreams(options, 'REÇUS', '')[0].name, 'Core Platform')
  assert.deepEqual(matchingStreams([], 'Fallback', ''), [])
})
