import test from 'node:test'
import assert from 'node:assert/strict'
import { auditLine, auditModels, auditRead, auditSkipped, leakAdvice, leakSettled, leakTitle, type Audit, type Leak } from '../src/releaseAudit.ts'

const clock = () => '14:02'
const audit = (more: Partial<Audit>): Audit => ({ id: 'a', release: 'r', status: 'running', step: 'read', portion: 11,
  portions: 40, problem: null, found: 0, open: false, at: 1, retry: null, stopping: false, can: { stop: true, again: false }, ...more })

test('the line says where an audit stands', () => {
  for (const [more, line] of [
    [{}, 'Audit: reading, 12 of 40'],
    [{ found: 2 }, 'Audit: reading, 12 of 40 · 2 findings'],
    [{ step: 'collect' }, 'Audit: collecting what is public'],
    [{ status: 'waiting' }, 'Audit: waiting'],
    [{ stopping: true }, 'Audit: stopping'],
    [{ status: 'done' }, 'Audit: nothing found'],
    [{ status: 'done', found: 1 }, 'Audit: 1 finding'],
    [{ status: 'stopped' }, 'Audit: stopped'],
    [{ status: 'failed', problem: 'GitHub did not answer.' }, 'Audit: failed · GitHub did not answer.'],
    [{ problem: 'Every model is at its usage limit.', retry: 5 },
      'Audit: reading, 12 of 40 · Every model is at its usage limit. · Goes on at 14:02'],
  ] as [Partial<Audit>, string][]) assert.equal(auditLine(audit(more), clock), line)
})

test('the report says who read what, and what nobody read', () => {
  assert.equal(auditModels({ models: [{ name: 'Claude Code sonnet', from: 1, to: 5 }] }), 'Claude Code sonnet')
  assert.equal(auditModels({ models: [{ name: 'Claude Code sonnet', from: 1, to: 2 }, { name: 'Codex sol', from: 3, to: 3 }] }),
    'Claude Code sonnet (1–2), Codex sol (3)')
  assert.equal(auditModels({ models: [] }), '')
  assert.equal(auditRead({ read: { commits: 1, texts: 2 } }), 'Material collected: 1 commit, 2 texts, 0 files, 0 images')
  assert.deepEqual(auditSkipped({ skipped: { 'lock file': { count: 3, names: ['a.lock', 'b.lock'] }, 'unseen pictures': { count: 2, names: [] } } }), [
    'Lock files · 3 · a.lock, b.lock and 1 more', 'Images left unopened · 2'])
})

test('a finding has a name, and what to do about it by its kind', () => {
  const leak = { kind: 'vault value', vault: true, entry: 'Deploy hook', group: 'key', in_commit: false } as Leak
  assert.equal(leakTitle(leak), 'Vault value · Deploy hook')
  assert.equal(leakTitle({ ...leak, entry: null }), 'Vault value')
  assert.equal(leakTitle({ kind: 'person', vault: false, entry: null }), 'Person')
  assert.equal(leakAdvice(leak).length, 1)
  const [what, old] = leakAdvice({ group: 'person', in_commit: true })
  assert.match(what, /edited comment/)
  assert.match(old, /GitHub Support/)
  assert.equal(leakSettled({ status: 'done', rotated: true, settled_by: null }), 'Rotated')
  assert.equal(leakSettled({ status: 'not_leak', rotated: false, settled_by: 'ada' }), 'Not a leak · ada')
})
