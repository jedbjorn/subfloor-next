import test from 'node:test'
import assert from 'node:assert/strict'
import { clicked } from '../src/selection.ts'

const ids = ['a', 'b', 'c', 'd', 'e']

test('a plain click toggles one row', () => {
  assert.deepEqual(clicked(ids, 'a', 'c', false), ['c'])
})

test('shift selects the rows between the last click and this one, either way', () => {
  assert.deepEqual(clicked(ids, 'b', 'd', true), ['b', 'c', 'd'])
  assert.deepEqual(clicked(ids, 'd', 'b', true), ['b', 'c', 'd'])
})

test('shift without a usable anchor acts like a plain click', () => {
  assert.deepEqual(clicked(ids, undefined, 'c', true), ['c'])
  assert.deepEqual(clicked(ids, 'gone', 'c', true), ['c'])
  assert.deepEqual(clicked(ids, 'a', 'gone', true), ['gone'])
})
