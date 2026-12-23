import { test } from 'node:test'
import assert from 'node:assert/strict'
import { starterCard, starterCards } from '../src/starters.ts'

test('each role offers at most four cards, and a question', () => {
  for (const role of ['DEV', 'PLN', 'REV', 'ADM'] as const) {
    const cards = starterCards(role, true)
    assert(cards.length <= 4, role)
    assert.equal(new Set(cards.map(c => c.key)).size, cards.length)
    assert.equal(cards.at(-1)?.key, 'question')
  }
})

test('admin tasks are for project admins, even when a draft remembers one', () => {
  assert.deepEqual(starterCards('ADM', false).map(c => c.key), ['question'])
  assert.equal(starterCard('ADM', false, 'add-machine'), undefined)
  assert.equal(starterCard('ADM', true, 'add-machine')?.label, 'Add a machine')
  assert.equal(starterCard('DEV', true, 'explore-idea'), undefined)
})
