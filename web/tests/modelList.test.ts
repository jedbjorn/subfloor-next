import { test } from 'node:test'
import assert from 'node:assert/strict'
import { effortChoices, optionText, updatedAgo } from '../src/modelList.ts'

test('options show the harness label first and the saved ID second', () => {
  assert.equal(optionText({ id: 'opus', label: 'Opus' }), 'Opus · opus')
  assert.equal(optionText({ id: 'guest-model', label: 'guest-model' }), 'guest-model')
  assert.equal(optionText({ id: 'gpt-6.3-astra' }), 'gpt-6.3-astra')
})

test('list age reads in whole units', () => {
  assert.equal(updatedAgo(null), '')
  assert.equal(updatedAgo(5), 'updated just now')
  assert.equal(updatedAgo(150), 'updated 2 min ago')
  assert.equal(updatedAgo(7300), 'updated 2 h ago')
  assert.equal(updatedAgo(3 * 86400 + 5), 'updated 3 d ago')
})

test('reported effort levels replace the built-in set only when known', () => {
  const all = ['low', 'medium', 'high', 'xhigh', 'max']
  assert.deepEqual(effortChoices(['low'], ['high'], all), ['low'])
  assert.deepEqual(effortChoices([], ['high'], all), ['high'])
  assert.deepEqual(effortChoices(undefined, undefined, all), all)
})
