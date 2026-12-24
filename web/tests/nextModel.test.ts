import { test } from 'node:test'
import assert from 'node:assert/strict'
import { modelLine, modelName, whyPassed, type Passed } from '../src/nextModel.ts'

const lead = (provider: Passed['provider'], model: string | null, effort: string | null = 'high') => ({ provider, model, effort })

test('a model goes by its name, any other id stays', () => {
  for (const [provider, id, name] of [
    ['codex', 'gpt-6.2-sol', 'Sol'], ['codex', 'gpt-7-astra', 'Astra'], ['claude', 'opus', 'Opus'],
    ['claude', 'claude-opus-5-6', 'Opus'], ['opencode', 'ollama-cloud/kimi-k3.1-pro', 'kimi-k3.1-pro'],
    ['claude', 'my-opus-build', 'my-opus-build'], ['codex', 'gpt-6.2-sol-mini', 'gpt-6.2-sol-mini'],
  ] as const) assert.equal(modelName(lead(provider, id)), name)
  assert.equal(modelName(lead('codex', null)), 'Codex default')
  assert.equal(modelLine(lead('codex', 'gpt-6.2-sol')), 'Sol - high')
  assert.equal(modelLine(lead('claude', 'opus', null)), 'Opus')
})

test('why a model is passed over, in a few words', () => {
  const now = new Date(2026, 11, 24, 9, 0)
  const at = (day: number, hour: number) => new Date(2026, 11, day, hour, 0).getTime() / 1000
  const sol = (more: Partial<Passed>): Passed => ({ ...lead('codex', 'gpt-6.2-sol'), why: 'full', ...more })
  assert.match(whyPassed(sol({ used: 100, until: at(24, 14) }), now), /^Sol is at its limit until \d/)
  assert.match(whyPassed(sol({ used: 100, until: at(26, 14) }), now), /26/)
  assert.equal(whyPassed(sol({ used: 92.6, until: null }), now), 'Sol is at 92% usage')
  assert.equal(whyPassed(sol({ why: 'signed_out' }), now), 'Sol is not available: Codex is signed out')
  assert.equal(whyPassed(sol({ why: 'unavailable' }), now), 'Sol is not available')
  assert.equal(whyPassed(sol({ why: 'unread' }), now), 'Sol has no current usage reading')
})
