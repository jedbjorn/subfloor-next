import assert from 'node:assert/strict'
import { test } from 'node:test'
import { gitEntries, gitName, offWords, pullState, type GitHubLink, type Pull } from '../src/gitWork.ts'
import { worstGit } from '../src/lib/ui/gitStates.ts'

const time = () => '14:02'
const none = { state: 'none' as const, total: 0, done: 0, failing: [] }
const pull = (change: Partial<Pull> = {}): Pull => ({
  number: 7, url: 'https://github.com/example/calculator/pull/7', title: 'Add a tax rate', state: 'open', draft: false,
  reviewed: true, head_moved: false, checks: { state: 'green', total: 1, done: 1, failing: [] }, mergeable: 'clean', problem: null, ...change,
})
const link = (change: Partial<GitHubLink> = {}): GitHubLink => ({ repository: 'example/calculator', adopted: false, found: '', ...change })

test('green is only what nothing holds up any more', () => {
  const of = (change: Partial<Pull>) => { const s = pullState(pull(change), time); return [s.state, s.words] }
  assert.deepEqual(of({}), ['ready', 'Ready to merge'])
  assert.deepEqual(of({ checks: none }), ['ready', 'Ready to merge'])
  assert.deepEqual(of({ mergeable: null }), ['ready', 'Ready to merge'])
  assert.deepEqual(of({ draft: true, reviewed: false }), ['unstable', 'Draft · Not reviewed'])
  assert.deepEqual(of({ draft: true }), ['unstable', 'Draft'])
  assert.deepEqual(of({ reviewed: false }), ['unstable', 'Not reviewed'])
  assert.deepEqual(of({ head_moved: true }), ['unstable', 'New commits since approval'])
  assert.deepEqual(of({ checks: { ...none, state: 'pending' } }), ['unstable', 'Waiting for checks'])
  assert.deepEqual(of({ checks: { ...none, state: 'pending', total: 3, done: 1 } }), ['unstable', 'Checks running · 1 of 3'])
  assert.deepEqual(of({ mergeable: 'dirty' }), ['unstable', 'Merge conflicts'])
  assert.deepEqual(of({ mergeable: 'behind' }), ['unstable', 'Behind the base branch'])
  assert.deepEqual(of({ mergeable: 'blocked' }), ['unstable', 'Blocked by repository rules'])
  assert.deepEqual(of({ problem: { kind: 'unreachable', since: 0 } }), ['unstable', 'GitHub unreachable since 14:02'])
  assert.deepEqual(of({ checks: { ...none, state: 'red', failing: ['Tests', 'Lint'] }, reviewed: false }), ['failed', 'Checks failed · Tests, Lint'])
  assert.deepEqual(of({ state: 'merged', checks: { ...none, state: 'red' } }), ['merged', 'Merged'])
  assert.deepEqual(of({ state: 'closed' }), ['closed', 'Closed without merging'])
})

test('the most serious unmerged one speaks for a chat', () => {
  assert.equal(worstGit(['merged', 'ready', 'unstable', 'failed']), 'failed')
  assert.equal(worstGit(['merged', 'ready', 'unstable']), 'unstable')
  assert.equal(worstGit(['ready', 'merged']), 'ready')
  assert.equal(worstGit(['merged', 'merged']), 'merged')
  assert.equal(worstGit([]), undefined)
})

test('work without a pull request says so, unless it is on the default branch', () => {
  const states = (git: Parameters<typeof gitEntries>[0], github = link()) => gitEntries(git, github, time).map(e => e.state)
  assert.deepEqual(states({ work: { run: 'r', stands: 'approved' } }), ['missing'])
  assert.deepEqual(states({ work: { run: 'r', stands: 'changed' } }), [])
  for (const stands of ['approved', 'changed'] as const) assert.deepEqual(states({ work: { run: 'r', stands } }, link({ repository: '' })), ['off'])
  assert.deepEqual(states({ work: { run: 'r', stands: 'merged' } }, link({ repository: '' })), ['merged'])
  assert.deepEqual(states(undefined, link({ repository: '' })), [])
  const two = gitEntries({ pulls: [pull({ state: 'merged' })], work: { run: 'r', stands: 'approved' } }, link(), time)
  assert.deepEqual(two.map(e => e.state), ['missing', 'merged'])
  assert.equal(gitName(two), '1 pull request · Latest work has none')
})

test('an icon alone says how it stands, and who can connect the project', () => {
  assert.equal(gitName(gitEntries({ pulls: [pull()] }, link(), time)), '#7 · Ready to merge')
  assert.equal(gitName(gitEntries({ pulls: [pull(), pull({ number: 8, reviewed: false })] }, link(), time)), '2 pull requests · Not reviewed')
  const off = link({ repository: '', reason: 'signed_out' })
  assert.equal(offWords(off, true), 'GitHub not connected · The server is not signed in to GitHub')
  assert.equal(offWords(off, false), 'GitHub not connected · The server is not signed in to GitHub · Only the server owner can connect it')
  assert.equal(offWords(link({ repository: '' }), true), 'GitHub not connected')
})
