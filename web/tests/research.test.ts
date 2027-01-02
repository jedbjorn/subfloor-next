import { test } from 'node:test'
import assert from 'node:assert/strict'
import { counts, leadLabel, reportBody, reportStart, researchMessage, researchModelKey, researchTitle } from '../src/research.ts'

test('receipts read as Research #N with counts and the lead used', () => {
  assert.equal(researchTitle({ number: 4, title: 'What changed in Rust?' }), 'Research #4 · What changed in Rust?')
  assert.equal(counts(1, 1), '1 search · 1 page')
  assert.equal(counts(0, 3), '0 searches · 3 pages')
  assert.equal(leadLabel({ id: 'sol', provider: 'codex', requested: 'sol', model: 'gpt-6.2-sol', effort: 'medium' }),
    'Sol · gpt-6.2-sol · medium')
  assert.equal(leadLabel({ id: 'sonnet', provider: 'claude', requested: 'sonnet', model: 'sonnet', resolved: 'claude-sonnet-5-5' }),
    'Sonnet · claude-sonnet-5-5')
  assert.equal(leadLabel(null), '')
})

test('new lead receipts name the model, with the level it used', () => {
  assert.equal(leadLabel({ id: 'luna', provider: 'codex', requested: 'luna', model: 'gpt-6-luna', effort: 'medium' }),
    'Luna · gpt-6-luna · medium')
  assert.equal(leadLabel({ id: 'haiku', provider: 'claude', requested: 'haiku', model: 'haiku', resolved: 'claude-haiku-example', effort: 'low' }),
    'Haiku · claude-haiku-example · low')
  const model = 'ollama-cloud/example-kimi:cloud'
  assert.equal(leadLabel({ id: 'opencode', provider: 'opencode', requested: model, model, effort: 'high' }),
    'Example Kimi:cloud · high')
  assert.equal(leadLabel({ id: 'flash', provider: 'opencode', requested: 'deepseek-flash', model: 'deepseek/deepseek-flash' }),
    'DeepSeek Flash · deepseek/deepseek-flash')
  assert.equal(leadLabel({ id: 'flash', provider: 'opencode', requested: 'deepseek/deepseek-chat', model: 'deepseek/deepseek-chat' }),
    'DeepSeek Chat')
})

test('the picker recognizes an old exact Flash choice as the OpenCode model', () => {
  const model = 'ollama-cloud/example-kimi:cloud'
  assert.equal(researchModelKey({ lead: 'flash', model }), researchModelKey({ lead: 'opencode', model }))
  assert.equal(researchModelKey({ lead: 'flash' }), 'flash')
  assert.equal(researchModelKey({ lead: 'luna' }), 'luna')
  assert.equal(researchModelKey(null), '')
})

test('failures show the fixed sentence for their code', () => {
  assert.equal(researchMessage({ status: 'failed', failure: 'timeout' }), 'The research ran out of time.')
  assert.equal(researchMessage({ status: 'failed', failure: 'unknown-code' }), 'The research harness stopped with an error.')
  assert.equal(researchMessage({ status: 'cancelled' }), 'Research cancelled.')
  assert.equal(researchMessage({ status: 'failed', failure: 'budget', message: 'From the server.' }), 'From the server.')
  assert.equal(researchMessage({ status: 'complete' }), '')
})

test('the report view lists sources itself', () => {
  assert.equal(reportBody('Rust 1.100 is out [1].\n\n## Sources\n1. [A](https://a.example/)\n'), 'Rust 1.100 is out [1].')
  assert.equal(reportBody('No list here.'), 'No list here.')
})

test('a long report opens with whole paragraphs, a shorter one in full', () => {
  assert.equal(reportStart('Short.'), 'Short.')
  const long = Array(5000).fill('A paragraph of a long report.').join('\n\n')
  const start = reportStart(long)
  assert(start.length <= 64 * 1024 && start.length > 60 * 1024 && start.endsWith('report.') && long.startsWith(start))
  assert.equal(reportStart('x'.repeat(70000)).length, 64 * 1024)
})
