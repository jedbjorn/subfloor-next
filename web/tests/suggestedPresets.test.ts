import { test } from 'node:test'
import assert from 'node:assert/strict'
import { suggest, suggestedIds, type Catalog } from '../src/suggestedPresets.ts'
import type { Role } from '../src/api.ts'
import type { Workload, Lead } from '../src/models.svelte.ts'

const catalog = ['gpt-6.9-astra', 'gpt-6.10-astra', 'gpt-8-astra-preview', 'gpt-7-astra-mini',
  'astral', 'my-astra', 'gpt-7.3-solar', 'gpt-7.3-sol', 'gpt-7.3-lunar', 'luna-2.0',
].map(id => ({ id, efforts: ['medium', 'high'] }))

test('matches whole families, prefers numeric releases and preserves exact IDs', () => {
  for (const list of [catalog, [...catalog].reverse()]) {
    assert.deepEqual(suggestedIds(list), { Astra: 'gpt-6.10-astra', Sol: 'gpt-7.3-sol',
      Luna: 'luna-2.0', Opus: 'opus', Sonnet: 'sonnet', Fable: 'fable' })
  }
  assert.equal(suggestedIds([{id: 'Sol', efforts: []}]).Sol, 'Sol')
})

test('applies advertised effort support to a cached model, manual selection or inherited model', () => {
  const list: Catalog = [{id: 'gpt-6-astra', efforts: ['medium', 'xhigh']}, {id: 'other', efforts: ['low']}]
  const ids = suggestedIds(list)
  assert.equal(suggest('DEV', 'big', 'codex', ids, list, 'other').effort, 'medium')
  const missing = suggest('DEV', 'medium', 'codex', ids, list, 'other')
  assert.deepEqual([missing.model, missing.effort], [null, 'low'])
  ids.Astra = ' other '
  assert.equal(suggest('REV', 'big', 'both', ids, list, '').fallback?.effort, 'low')
  const planner = suggest('PLN', 'big', 'claude', ids, list, '')
  assert.deepEqual([planner.model, planner.effort, planner.fallback], ['fable', 'high', null])
})

test('all 16 pairs in both directions and single-provider setup', () => {
  const ids = { ...suggestedIds(catalog), Fable: 'my-planner-id' }
  const dev = ['Astra high / Opus high', 'Sol high / Sonnet high', 'Sol medium / Sonnet medium', 'Luna medium / Sonnet low']
  const matrix = {
    DEV: dev, ADM: dev,
    PLN: ['Fable high / Astra high', 'Opus high / Sol high', 'Sonnet medium / Sol medium', 'Sol medium / Sonnet medium'],
    REV: ['Opus high / Astra medium', 'Sonnet high / Sol high', 'Sonnet medium / Sol medium', 'Sonnet medium / Sol medium'],
  }
  function describe(lead: Lead) {
    return Object.keys(ids).find(key => ids[key] === lead.model) + ' ' + lead.effort
  }
  for (const role of Object.keys(matrix) as Role[]) {
    const workloads: Workload[] = ['big', 'medium', 'quick', 'question']
    const pairs = workloads.map(workload => {
      const pair = suggest(role, workload, 'both', ids, catalog, '')
      assert.equal(pair.fallback?.allow_unknown, false)
      assert.notEqual(pair.provider, pair.fallback!.provider)
      for (const choice of ['codex', 'claude'] as const) {
        const one = suggest(role, workload, choice, ids, catalog, '')
        assert.equal(one.fallback, null)
        assert.equal(one.provider, choice)
        assert.equal(describe(one), describe(choice === pair.provider ? pair : pair.fallback!))
      }
      return describe(pair) + ' / ' + describe(pair.fallback!)
    })
    assert.deepEqual(pairs, matrix[role])
  }
  // REV comes from another AI family than the one that builds.
  for (const workload of ['big', 'medium', 'quick', 'question'] as Workload[])
    assert.notEqual(suggest('REV', workload, 'both', ids, catalog, '').provider, suggest('DEV', workload, 'both', ids, catalog, '').provider)
})
