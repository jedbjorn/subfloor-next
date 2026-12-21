import { test } from 'node:test'
import assert from 'node:assert/strict'
import { currentUsage } from '../src/usage.ts'

const start = Date.UTC(2026, 11, 20, 23, 58)
const checked_at = new Date(start).toISOString()
const fiveMinutes = 300_000
const reset = (start + 2 * fiveMinutes) / 1000

test('below-reserve observations expire after five minutes, even with a future reset', () => {
  for (const used of [0, 75, 89.99]) {
    for (const until of [null, reset]) {
      const row = { used, reset: until, checked_at }
      assert.equal(currentUsage(row, start + fiveMinutes), used)
      assert.equal(currentUsage(row, start + fiveMinutes + 1), null)
    }
  }
  assert.equal(currentUsage({used: 75, reset}, start), null)
  assert.equal(currentUsage({used: null, reset, checked_at}, start), null)
})

test('90% or more stays reserved until reset, or five minutes without one', () => {
  for (const used of [90, 99.9, 100]) {
    const row = { used, reset, checked_at }
    assert.equal(currentUsage(row, reset * 1000 - 1), used)
    assert.equal(currentUsage(row, reset * 1000), null)
    assert.equal(currentUsage({ ...row, reset:null }, start + fiveMinutes), used)
    assert.equal(currentUsage({ ...row, reset:null }, start + fiveMinutes + 1), null)
  }
})

test('a provider reset ends even a recent observation', () => {
  for (const used of [10, 95]) {
    const row = { used, reset: start / 1000 + 1, checked_at }
    assert.equal(currentUsage(row, start + 999), used)
    assert.equal(currentUsage(row, start + 1000), null)
  }
})
