import { test } from 'node:test'
import assert from 'node:assert/strict'
import { starterCard, starterCards } from '../src/starters.ts'

test('each role offers a few cards, and a question', () => {
  for (const role of ['DEV', 'PLN', 'REV', 'ADM'] as const) {
    const cards = starterCards(role, true)
    assert(cards.length <= 5, role)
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

test('a task offered elsewhere is no card, and an admin can still begin it', () => {
  assert(!starterCards('ADM', true).some(card => card.key === 'read-instructions'))
  assert.match(starterCard('ADM', true, 'read-instructions')?.opening ?? '', /instruction files/)
  assert.equal(starterCard('ADM', false, 'read-instructions'), undefined)
  assert.equal(starterCard('DEV', true, 'read-instructions'), undefined)
})

test('new work begins with PLN, a fix with DEV', () => {
  assert.equal(starterCard('DEV', true, 'mini-sprint'), undefined)
  assert.equal(starterCards('PLN', true)[0].key, 'mini-sprint')
  assert.equal(starterCards('DEV', true)[0].key, 'quick-fix')
})
