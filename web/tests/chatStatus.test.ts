import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ago, blocked, cache, marker, size, tokens, type ChatContext } from '../src/chatStatus.ts'

const now = Date.parse('2026-12-22T12:00:00Z')
const minutes = (n: number) => new Date(now - n * 60_000).toISOString()
const chat = (patch: Partial<ChatContext>): ChatContext => ({
  provider: 'claude', model: 'opus', last_message_at: minutes(5), context_tokens: 184_000, cached_tokens: 170_000,
  cache_write_tokens: 2000, context_window: 1_000_000, limit: 500_000, measured_at: minutes(5),
  model_activity_at: minutes(5), burn: 2_400_000, cache_minutes: 60, idle_minutes: 50, idle_auto: true,
  large: 150_000, floor: 100_000, compact: { supported: true, available: true, busy: false, pending: null },
  compactions: [], server_time: new Date(now).toISOString(), ...patch,
})

test('token counts read short', () => {
  assert.deepEqual([950, 18_400, 184_000, 999_400, 999_600, 1_240_000, 12_400_000].map(tokens),
    ['950', '18k', '184k', '999k', '1M', '1.2M', '12M'])
  assert.equal(size(chat({})), '184k of 500k')
  assert.equal(size(chat({ limit: null, context_window: 200_000 })), '184k of 200k')
  assert.equal(size(chat({ limit: null, context_window: null })), '184k')
  assert.equal(size(chat({ context_tokens: null })), null)
})

test('relative times', () => {
  assert.deepEqual([0, 59_000, 5 * 60_000, 3 * 3600_000, 50 * 3600_000].map(ago),
    ['just now', 'just now', '5 min ago', '3 h ago', '2 d ago'])
})

test('the cache clock nudges only large chats, and never under the floor', () => {
  assert.deepEqual(cache(chat({}), now), { phase: 'warm', left: 55 })
  assert.deepEqual(cache(chat({ model_activity_at: minutes(42) }), now), { phase: 'near', left: 18 })
  assert.deepEqual(cache(chat({ model_activity_at: minutes(61) }), now), { phase: 'cold' })
  // Codex: 45 minute cache, 25 minute idle wait.
  const codex = { provider: 'codex', cache_minutes: 45, idle_minutes: 25 }
  assert.deepEqual(cache(chat({ ...codex, model_activity_at: minutes(16) }), now), { phase: 'near', left: 29 })
  assert.deepEqual(cache(chat({ ...codex, model_activity_at: minutes(46) }), now), { phase: 'cold' })
  for (const small of [120_000, 99_999, null]) {
    assert.deepEqual(cache(chat({ context_tokens: small, model_activity_at: minutes(61) }), now), { phase: 'none' })
  }
  assert.deepEqual(cache(chat({ cache_minutes: null, model_activity_at: minutes(61) }), now), { phase: 'none' })
  // The server's clock decides, not this device's.
  assert.deepEqual(cache(chat({ model_activity_at: minutes(30) }), now, 31 * 60_000), { phase: 'cold' })
})

test('transcript markers and Compact refusals', () => {
  const base = { id: 'k', cause: 'manual' as const, detail: null, run_id: 'r', created_at: minutes(1), finished_at: minutes(0) }
  assert.deepEqual(marker({ ...base, status: 'done', tokens_before: 412_000, tokens_after: 38_000 }),
    { ok: true, text: 'Compacted · 412k → 38k · Manual' })
  assert.deepEqual(marker({ ...base, cause: 'idle', status: 'done', tokens_before: 182_000, tokens_after: 41_000 }),
    { ok: true, text: 'Compacted while idle · 182k → 41k' })
  assert.deepEqual(marker({ ...base, cause: 'automatic', status: 'done', tokens_before: 500_000, tokens_after: 96_000 }),
    { ok: true, text: 'Compacted at limit · 500k → 96k' })
  assert.deepEqual(marker({ ...base, cause: 'automatic', status: 'done', tokens_before: null, tokens_after: 31_000 }),
    { ok: true, text: 'Compacted at limit · now 31k' })
  assert.deepEqual(marker({ ...base, status: 'failed', tokens_before: 1, tokens_after: null, detail: 'Not enough messages to compact.' }),
    { ok: false, text: 'Compaction failed · Not enough messages to compact.' })
  assert.equal(marker({ ...base, cause: 'idle', status: 'skipped', tokens_before: 1, tokens_after: null }), null)
  assert.equal(blocked(chat({})), null)
  assert.equal(blocked(chat({ context_tokens: 90_000 })), 'Compact helps once a chat passes 100k.')
  assert.equal(blocked(chat({ compact: { supported: true, available: true, busy: true, pending: null } })), 'Compact when this turn finishes.')
  assert.equal(blocked(chat({ compact: { supported: true, available: true, busy: false, pending: 'running' } })), 'Compacting…')
  assert.equal(blocked(chat({ compact: { supported: true, available: false, busy: false, pending: null } })), 'No saved session to compact yet.')
})
