import { test } from 'node:test'
import assert from 'node:assert/strict'
import { openingOf, readySpecs, startedWith, starterCard, starterCards, withSkill } from '../src/starters.ts'
import { quickIcons } from '../src/lib/ui/quickIcons.ts'
import type { StreamRef } from '../src/api.ts'
import type { Plan } from '../src/planning.ts'

const keys = (role: 'DEV' | 'PLN' | 'REV' | 'ADM', admin = true, team = true) => starterCards(role, admin, team).map(c => c.key)

test('each role has its own quick starts', () => {
  assert.deepEqual(keys('PLN'), ['start-spec', 'mini-sprint', 'start-sprint'])
  assert.deepEqual(keys('DEV'), ['ui-fix'])
  assert.deepEqual(keys('REV'), ['data-leak-audit', 'ram-audit', 'test-audit'])
  assert.deepEqual(keys('ADM'), ['flag-sweep', 'add-machine', 'set-up-project', 'admin-work'])
  assert.deepEqual(keys('PLN', true, false), ['start-spec', 'mini-sprint'])
})

test('admin tasks are for project admins, even when a draft remembers one', () => {
  assert.deepEqual(keys('ADM', false), ['flag-sweep'])
  assert.equal(starterCard('ADM', false, 'add-machine'), undefined)
  assert.equal(starterCard('DEV', true, 'mini-sprint'), undefined)
  assert.equal(starterCard('DEV', true, 'quick-fix'), undefined)
  assert.equal(startedWith('explore-idea'), undefined)
})

test('a task offered elsewhere is no card, and an admin can still begin it', () => {
  assert(!starterCards('ADM', true).some(card => card.key === 'read-instructions'))
  assert.match(openingOf(starterCard('ADM', true, 'read-instructions')) ?? '', /instruction files/)
  assert.equal(starterCard('ADM', false, 'read-instructions'), undefined)
  assert.equal(starterCard('DEV', true, 'read-instructions'), undefined)
})

test('a clean-up is offered for the list the server names, first with PLN', () => {
  const stream: StreamRef = { id: 's', number: 7, name: 'Project memory' }
  const offered = (list: { stream: StreamRef | null; count: number } | null, role: 'PLN' | 'DEV' = 'PLN') => starterCards(role, false, true, list)
  const [card, ...others] = offered({ stream, count: 14 })
  assert.deepEqual([card.key, card.label, card.line], ['decisions-maintenance', 'Review 14 decisions for Project memory', 'Confirm what still holds.'])
  assert.deepEqual(others.map(c => c.key), keys('PLN'))
  // The click sends the list, and the words that were typed with it.
  assert.equal(card.opens, 'now')
  assert.equal(withSkill(card, ''), '$decisions-maintenance Stream #7 · Project memory')
  assert.equal(withSkill(card, 'Start with prices'), '$decisions-maintenance Stream #7 · Project memory Start with prices')
  const [whole] = offered({ stream: null, count: 17 })
  assert.equal(whole.label, 'Review 17 decisions for the whole project')
  assert.equal(withSkill(whole, ''), '$decisions-maintenance the whole project')
  // None without a list, nor with another role. The chat it began keeps its name.
  assert.deepEqual(offered(null).map(c => c.key), keys('PLN'))
  assert.deepEqual(offered({ stream, count: 14 }, 'DEV').map(c => c.key), keys('DEV'))
  assert.equal(starterCard('PLN', false, card.key)?.label, 'Decisions maintenance')
  assert.equal(startedWith(card.key)?.label, 'Decisions maintenance')
})

test('one icon per task, and none without one', () => {
  const all = (['PLN', 'DEV', 'REV', 'ADM'] as const).flatMap(r => keys(r))
  assert.deepEqual([...all, 'read-instructions', 'decisions-maintenance'].sort(), Object.keys(quickIcons).sort())
  // One piece of each is lit.
  for (const [key, drawing] of Object.entries(quickIcons)) assert.match(drawing, /class="[^"]*\b(b3|hot)\b/, key)
})

test('an audit goes by its skill, also with words', () => {
  for (const audit of starterCards('REV', false)) {
    assert.equal(audit.workload, 'big')
    assert.equal(audit.opens, 'now')
    assert.equal(withSkill(audit, ''), '')
    assert.equal(withSkill(audit, 'the import page'), '$' + audit.key + ' the import page')
    assert.equal(openingOf(audit), undefined)
  }
  assert.equal(withSkill(starterCard('PLN', true, 'start-spec')!, 'a calendar'), 'a calendar')
  assert.match(openingOf(starterCard('ADM', true, 'add-machine'))!, /machine/)
})

test('a spec is ready when it is agreed, free and not built', () => {
  const feature = (id: string, more = {}) => ({ id, number: +id, status: 'next', criteria: 'It works', blockers: [], ...more })
  const spec = (feature_id: string, more = {}) => ({ kind: 'spec', feature_id, retired: false, frozen: false, ...more })
  const plan = {
    features: [feature('1', { status: 'near_term' }), feature('2'), feature('3', { criteria: ' ' }), feature('4', { blockers: ['1'] }),
      feature('5', { status: 'shipped' }), feature('6', { blockers: ['5'] }), feature('7'), feature('8'), feature('9', { status: 'brainstorm' }),
      feature('10', { delivered: {} })],
    docs: ['1', '2', '3', '4', '5', '6', '8', '9', '10'].map(id => spec(id)).concat(spec('7', { frozen: true })),
    runs: [{ kind: 'sprint', feature_id: '8', status: 'running' }],
  } as unknown as Plan
  assert.deepEqual(readySpecs(plan, s => s === 'running').map(f => f.number), [2, 6, 1])
})
