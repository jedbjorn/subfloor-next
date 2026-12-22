import { test } from 'node:test'
import assert from 'node:assert/strict'
import { documentLabel, featureLabel, matchesItem, reference, specLabel, streamLabel } from '../src/references.ts'
import { rulingText } from '../src/planning.ts'
import type { Decision } from '../src/api.ts'

test('number, independent revision and saved title stay visible without an inferred identity', () => {
  const saved = { id: 'opaque', number: 42, revision: 3, title: 'Reçus / [EU] & VAT' }
  assert.equal(documentLabel({ ...saved, kind: 'spec' }), 'Spec #42 · Reçus / [EU] & VAT · revision 3')
  assert.equal(documentLabel({ ...saved, kind: 'doc' }), 'Doc #42 · Reçus / [EU] & VAT · revision 3')
  assert.equal(streamLabel({ number: 9, name:'Navigation' }), 'Stream #9 · Navigation')
  assert.equal(featureLabel(null), 'Feature unavailable')
  assert.equal(specLabel({ ...saved, number: null }), 'Spec Number unavailable · Reçus / [EU] & VAT · revision 3')
  assert.equal(reference({ number: 1, title: null }), '#1 · Name unavailable')
  assert.equal(reference({ number: -3, title: '\u202e \u202c' }), 'Number unavailable · Name unavailable')
})

test('numbers have exact search semantics, including lookalikes and markup in the title', () => {
  const title = 'First\nnext\t\u202e<img>\u202c'
  const item = { id:'opaque', number:12, title }
  const label = reference(item, 'Flag')
  assert.equal(label, 'Flag #12 · First next <img>')
  assert.equal(item.title, title)
  assert(matchesItem(' #12 ', item, label))
  assert(!matchesItem('#1', item, label, 'Feature #1 · A linked card'))
  assert(matchesItem('first NEXT <IMG>', item, label))
  assert(matchesItem('Feature #1', item, label, 'Feature #1 · A linked card'))
})

test('plain headings are shown once and inline Markdown remains available in a decision body', () => {
  const plain = { body: 'Save the last view.', title: 'Save the last view.' } as Decision
  assert.equal(rulingText(plain), '')
  assert.equal(rulingText({ ...plain, body: plain.title + '\n\nIt saves a click.' }), 'It saves a click.')
  assert.equal(rulingText({ ...plain, body: '# Save the last view.\n\nUse **local** storage.' }).trim(), 'Use **local** storage.')
  const link = '[Saved view](https://example.test/)'
  assert.equal(rulingText({ ...plain, body: link, title: link }), link)
})
