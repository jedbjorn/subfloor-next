import { strict as assert } from 'node:assert'
import test from 'node:test'
import { allowable, findingKind, findingPlace, refusalLine, replacedLine } from '../src/refusal.ts'
import type { Refusal } from '../src/api.ts'

const refusal: Refusal = {
  id: 'x', run_id: 'r', project_id: 'p', project_name: 'Calculator', conversation_id: 'c',
  repository: 'example/calculator', since: 0, can_allow: true, can_repair: true,
  findings: [
    { place: 'src/app.ts', line: 12, kind: 'Stripe key', key: 'a' },
    { place: 'src/other.ts', line: 3, kind: 'Stripe key', key: 'a' },
    { place: 'a file name', kind: 'npm token', key: 'b' },
    { place: 'commit message', line: 2, commit: '0123456789ab', name: 'Deploy key' },
    { place: 'x', line: 1 },
  ],
}

test('findings read as a place and a kind', () => {
  assert.deepEqual(refusal.findings.map(findingPlace), ['src/app.ts:12', 'src/other.ts:3', 'a file name',
    'commit message:2 · unsent commit 0123456789ab', 'x:1'])
  assert.deepEqual(refusal.findings.map(findingKind).slice(2),
    ['Looks like a real npm token', 'Vault value · Deploy key', 'Vault value'])
  assert.equal(refusalLine(refusal), 'Not sent to GitHub: 5 secrets found')
  assert.equal(refusalLine({ ...refusal, findings: [refusal.findings[0]] }), 'Not sent to GitHub: a secret found')
})

test('a private detail reads with its stand-in', () => {
  const detail = { place: 'src/app.ts', line: 3, kind: 'home folder', key: 'c', stand_in: '/home/you' }
  assert.equal(findingKind(detail), 'Home folder · /home/you')
  assert.equal(refusalLine({ findings: [detail] }), 'Not sent to GitHub: a private detail found')
  assert.equal(refusalLine({ findings: [detail, detail] }), 'Not sent to GitHub: 2 private details found')
  assert.equal(refusalLine({ findings: [...refusal.findings, detail] }), 'Not sent to GitHub: 6 secrets and private details found')
  assert.equal(replacedLine({ findings: [detail] }), '1 private detail replaced')
  assert.equal(replacedLine({ findings: [detail, detail, detail] }), '3 private details replaced')
})

test('each key has one Allow and a vault value none', () => {
  assert.deepEqual([...allowable(refusal)], [0, 2])
})
