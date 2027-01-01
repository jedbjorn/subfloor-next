import assert from 'node:assert/strict'
import { test } from 'node:test'
import { chosenOver, filled, merged, mergedBody, mergedPart } from '../src/lastSave.ts'

test('a save changes what the person changed and nothing else', () => {
  const opened = { title: 'Invoice', status: 'next', summary: 'Old', stream_id: null as string | null }
  const live = { title: 'Invoice', status: 'shipped', summary: 'Other', stream_id: 's1' }
  assert.deepEqual(merged(opened, { ...opened, title: 'Invoices' }, live), { ...live, title: 'Invoices' })
  assert.deepEqual(merged(opened, { ...opened }, live), live)
  // Both changed it: the last save wins, here only.
  assert.deepEqual(merged(opened, { ...opened, summary: 'Mine' }, live), { ...live, summary: 'Mine' })
  assert.deepEqual(merged(opened, { ...opened, status: 'retired' }, opened), { ...opened, status: 'retired' })
})

test('lists take what was added and removed', () => {
  assert.deepEqual(merged(['a', 'b'], ['a', 'b', 'mine'], ['a', 'b', 'other']), ['a', 'b', 'other', 'mine'])
  assert.deepEqual(merged(['a', 'b'], ['b'], ['a', 'b', 'other']), ['b', 'other'])
  assert.deepEqual(merged(['a', 'b'], ['a', 'b', 'mine'], ['b']), ['b', 'mine'])
  assert.deepEqual(merged(['a', 'b'], ['a', 'b'], ['b']), ['b'])
  assert.deepEqual(merged(['a', 'b'], ['a', 'same'], ['a', 'b', 'same']), ['a', 'same'])
  assert.deepEqual(merged([], ['a'], []), ['a'])
  // Rows without a name are what they are.
  const key = (name: string) => ({ source: 'check', name, issuer: 1 })
  assert.deepEqual(merged([key('unit')], [], [key('unit'), key('lint')]), [key('lint')])
})

test('named checks keep their own changes and the order the person gave them', () => {
  const lint = { label: 'Lint', script: 'lint' }, unit = { label: 'Unit', script: 'unit' }, docs = { label: 'Docs', script: 'docs' }
  const other = { label: 'Unit', script: 'unit --all' }
  assert.deepEqual(merged([lint, unit], [{ ...lint, script: 'lint -q' }, unit], [lint, other, docs]),
    [{ ...lint, script: 'lint -q' }, other, docs])
  assert.deepEqual(merged([lint, unit], [unit, lint], [lint, other, docs]), [other, lint, docs])
  assert.deepEqual(merged([lint, unit], [unit], [lint, other]), [other])
  assert.deepEqual(merged([lint, unit], [lint, unit, docs], [unit]), [unit, docs])
  // A row removed elsewhere stays when this person was writing in it.
  assert.deepEqual(merged([lint, unit], [lint, other], [lint]), [lint, other])
})

test('an answer written below a text stays below the new one', () => {
  const live = 'Which port?\n\nAnswer: the free one'
  assert.equal(merged('Which port?', 'Which port should it use?', live), 'Which port should it use?\n\nAnswer: the free one')
  assert.equal(merged('Which port?', 'Mine', 'Which ports?'), 'Mine')
})

test('a text that is saved already is not added twice', () => {
  const both = 'make test\nmake lint'
  assert.equal(merged('make test', both, both), both)
  assert.deepEqual(merged({ verify: 'make test' }, { verify: both }, { verify: both }), { verify: both })
  // Saved, answered, and Save pressed again because the screen could not be read.
  assert.equal(merged('make test', both, both + '\n\nAnswer: yes'), both + '\n\nAnswer: yes')
  assert.equal(merged('Which port?', 'Which?', 'Which?\n\nAnswer: any'), 'Which?\n\nAnswer: any')
  // A line the person took out stays out.
  assert.equal(merged('Which port?\nOld line', 'Which port?', 'Which port?\nOld line\n\nAnswer: any'), 'Which port?\n\nAnswer: any')
})

test('lines taken away from the end stay out, whatever became of them meanwhile', () => {
  // The last paragraph, the last line, and all but the first line.
  assert.equal(merged('A\n\nOld step', 'A', 'A\n\nNew step'), 'A')
  assert.equal(merged('A\n\nOld step', 'A\n\n', 'A\n\nNew step'), 'A\n\n')
  assert.equal(merged('make test\nmake lint', 'make test', 'make test\nmake docs'), 'make test')
  assert.equal(merged('A\nB\nC', 'A', 'A\nOther\nC'), 'A')
  assert.deepEqual(merged({ title: 'Steps', body: 'A\nOld' }, { title: 'Steps', body: 'A' }, { title: 'Plan', body: 'A\nNew' }),
    { title: 'Plan', body: 'A' })
})

test('a flag without a text keeps the first words and the answer, once', () => {
  assert.equal(mergedBody('', 'Mine', 'Answer: any'), 'Mine\n\nAnswer: any')
  assert.equal(mergedBody('', 'Mine', 'Mine'), 'Mine')
  assert.equal(mergedBody('', 'Mine', 'Mine\n\nAnswer: any'), 'Mine\n\nAnswer: any')
  assert.equal(mergedBody('', '', 'Answer: any'), 'Answer: any')
  assert.equal(mergedBody('Old', 'Mine', 'Old'), 'Mine')
})

test('a skill is never left without a role, which would be every role', () => {
  const opened = ['PLN', 'DEV'], form = ['DEV'], live = ['PLN']
  assert.deepEqual(merged(opened, form, live), [])
  assert.deepEqual(filled(merged(opened, form, live), form), form)
  assert.deepEqual(filled(['REV'], form), ['REV'])
})

test('a changed default is set here, also when it was reset elsewhere', () => {
  const was = { value: 3, source: 'project' }, reset = { value: 5, source: 'global' }
  assert.deepEqual(mergedPart(was, { value: 7, source: 'project' }, reset), { value: 7, source: 'project' })
  assert.deepEqual(mergedPart(was, { ...was }, reset), reset)
  assert.deepEqual(mergedPart(was, reset, { value: 4, source: 'project' }), reset)
  assert.deepEqual(mergedPart({ value: 5, source: 'global' }, { value: 5, source: 'project' }, reset), { value: 5, source: 'project' })
})

test('inner fields of a default and what it comes from are apart', () => {
  const part = (review: boolean, helpers: string[], source: string) => ({ quick: { value: { review, helpers }, source } })
  assert.deepEqual(merged(part(false, [], 'global'), part(false, ['big'], 'project'), part(true, [], 'project')),
    part(true, ['big'], 'project'))
  // No sprint before, one now.
  assert.deepEqual(merged<{ sprint: object | null }>({ sprint: null }, { sprint: { repairs: 1 } }, { sprint: null }), { sprint: { repairs: 1 } })
})

test('one choice is kept whole', () => {
  const lead = { provider: 'codex', model: 'a', effort: 'high' }, other = { provider: 'claude', model: 'b', effort: 'max' }
  assert.equal(chosenOver(lead, { ...lead }, other), other)
  assert.deepEqual(chosenOver(lead, { ...lead, effort: 'low' }, other), { ...lead, effort: 'low' })
})
