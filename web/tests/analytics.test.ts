import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buckets, niceMax, tokens, totals, type Session } from '../src/analytics.ts'

const now = new Date(2026, 11, 25, 18).getTime()
const at = (day: number, hour: number) => new Date(2026, 11, day, hour).getTime()
const session = (more: Partial<Session>): Session => ({
  chat: 'c', project: 'p', project_name: 'P', shell: 'DEV', harness: 'codex', models: null, title: null,
  status: 'ok', session: null, started: at(25, 10), ended: at(25, 11), input: 100, output: 100,
  cache_read: null, cache_write: null, reasoning: null, spans: [[at(25, 10), at(25, 11)]], ...more,
})

test('per shell divides by the shells of the day and leaves out what has none', () => {
  const sessions = [session({}), session({ shell: 'REV' }), session({ shell: null, input: 1000 })]
  const raw = buckets(sessions, 7, 'raw', null, now).buckets.at(-1)!
  assert.equal(raw.value, 1500)
  assert.equal(buckets(sessions, 7, 'avg', null, now).buckets.at(-1)!.value, 200)
  assert.equal(totals(sessions, 7, 'avg', now).value.input, 100)
  assert.equal(totals(sessions, 7, 'avg', now).value.reasoning, null)
})

test('shell hours spread a turn over midnight and count a shared stretch once', () => {
  const spans: [number, number][] = [[at(24, 23), at(25, 1)]]
  const night = session({ started: at(24, 23), ended: at(25, 1), spans })
  const helper = session({ harness: 'claude', started: at(24, 23), ended: at(25, 1), spans })
  const { buckets: days, matched } = buckets([night, helper], 2, 'hours', null, now)
  assert.equal(matched, 2)
  assert.deepEqual(days.map(b => [b.hours, b.tokens, b.value]), [[1, 200, 200], [1, 200, 200]])
})

test('a day without recorded hours has no rate', () => {
  const found = totals([session({ spans: [] })], 7, 'hours', now)
  assert.equal(found.value.input, null)
  assert.equal(found.unmatched, 1)
  assert.equal(buckets([session({ spans: [] })], 7, 'hours', null, now).buckets.at(-1)!.value, null)
})

test('the chart scale and the short figures', () => {
  assert.deepEqual([0, 3, 17300, 100].map(niceMax), [1, 5, 20000, 100])
  assert.deepEqual([null, 900, 7160, 2.5e6, 1.2e9].map(tokens), ['—', '900', '7.2k', '2.5M', '1.2B'])
})
