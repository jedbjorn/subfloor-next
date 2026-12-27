import { test } from 'node:test'
import assert from 'node:assert/strict'
import { recordedExecution } from '../src/timing.ts'
import { boardColumn, boardTitle, checkLabel, concluded, liveRound, matchesWork, outcome, plannerOf, prerequisites, roundName, routeWhy, turnCount, turnText, workLabel } from '../src/delivery.ts'
import type { Delivery, Status, WorkUnit } from '../src/api.ts'

test('work search uses the stored assignment number, even with ambiguous scope and prompt text', () => {
  const run = { kind: 'build', work_ref: { id: 'run', number: 12, title: 'Recent filters' },
    feature_ref: { id: 'feature', number: 1, title: 'Saved views' } } as const
  assert.equal(workLabel(run), 'Quick fix #12 · Recent filters')
  assert.equal(matchesWork('#1', run, 'see #1'), false)
  for (const q of ['#12', 'Recent filters', 'Feature #1 · Saved views']) assert(matchesWork(q, run))
  assert.equal(workLabel({ kind: 'sprint', work_ref: null }), 'Sprint Number unavailable · Name unavailable')
})

test('a Build has the name it was launched with, and a quick fix is still found by its old one', () => {
  const build = (label: 'Quick fix' | 'Mini-sprint') =>
    ({ kind: 'build', work_ref: { id: 'run', number: 4, title: 'Round totals', label }, feature_ref: null }) as const
  const quick = build('Quick fix'), mini = build('Mini-sprint')
  assert.equal(workLabel(quick), 'Quick fix #4 · Round totals')
  assert.equal(workLabel(mini), 'Mini-sprint #4 · Round totals')
  for (const q of ['quick fix', 'Quick fix #4', 'mini-sprint #4', 'Mini-sprint #4 · Round totals', '#4']) assert(matchesWork(q, quick), q)
  // Without a number it is the kind of work, not an old name.
  assert(matchesWork('mini-sprint', mini) && !matchesWork('mini-sprint', quick))
})

test('a unit with its own run is named by its sprint and unit', () => {
  const run = { kind: 'build', work_ref: { id: 'run', number: 12, title: 'Import rates', unit: 2 }, feature_ref: null } as const
  assert.equal(workLabel(run), 'Sprint #12 · Unit 2 · Import rates')
  assert(matchesWork('#12', run))
})

test('rounds the default branch made are not repairs', () => {
  const round = { tree: 't', base: 'b', check: 'passed' } as const
  const rounds = [round, { ...round, sync: { carried: 1 } }, { ...round, sync: { conflicts: ['a'] } },
    { ...round, sync: { conflicts: ['a'], resolved: true } }, round]
  assert.deepEqual(rounds.map((_, i) => roundName(rounds, i)), ['Original', 'Synced with the default branch',
    'Conflicts with the default branch', 'Conflicts resolved', 'Repair 1'])
})

test('active and prerequisite labels use immutable unit IDs, never execution order', () => {
  const unit: WorkUnit = { id: 2, order: 1, title: 'Trace totals', kind: 'report', requires: [], state: 'done' }
  const active: WorkUnit = { id: 1, order: 2, title: 'Add both fees', kind: 'build', requires: [2], state: 'active' }
  const units = [unit, active]
  assert.equal(prerequisites(active, units), 'After #2 · Trace totals')
  assert.equal(prerequisites(active, []), 'After #2 · Name unavailable')
  assert.equal(result('running', { ...approved, units, stage: 'development', active_unit: 1 }).label, 'DEV unit #1 · Add both fees')
})

const reviewer = { provider: 'claude', model: 'sonnet', effort: null } as const
const approved: Delivery = {
  stage: 'approved', reviewer, fallback: null, repairer: null, repair_route_reason: null,
  rounds: [{ tree: 'new', base: 'same', reviewer, check: 'passed', verdict: 'approved', evidence: 'Observed the result' }],
}

function result(status: Status, delivery: Delivery | null, outdated = false, kind: 'sprint' | 'build' = 'sprint') {
  return outcome({ status, kind, delivery }, outdated)
}

test('a saved check and an independently approved sprint have different outcomes', () => {
  assert.equal(result('verified', null).label, 'Check passed')
  assert.equal(result('verified', approved).label, 'Review approved')
  assert.equal(result('running', { ...approved, stage: 'repair' }).label, 'DEV repair 1')
  assert.equal(result('blocked', { ...approved, stage: 'changes_requested' }).label, 'Changes requested')
  assert.equal(checkLabel('pending', false), 'Check incomplete')
})

test('interruption, target changes and stale checks cannot turn into a reviewed success', () => {
  for (const status of ['blocked', 'cancelled', 'failed'] as const) {
    assert.equal(result(status, approved).status, status)
  }
  assert.notEqual(result('verified', approved, true).status, 'verified')
  assert.notEqual(result('verified', { ...approved, rounds: [] }).status, 'verified')
  assert.notEqual(result('verified', { ...approved, rounds: [{ ...approved.rounds[0], evidence: '' }] }).status, 'verified')
  const afterRepair: Delivery = { ...approved, rounds: [...approved.rounds, { tree: 'newer', base: 'same', check: 'failed' }] }
  assert.notEqual(result('verified', afterRepair).status, 'verified')
})

test('PLN conclusion needs the saved spec, docs, review and requested drive on the final candidate', () => {
  const full: Delivery = {
    ...approved, planner: reviewer, stage: 'concluded',
    plan: { planner: reviewer, feasible: true, reason: 'Dev is ready', tree: 'before' },
    conclusion: { planner: reviewer, summary: 'Complete', spec_id: 'spec', doc_id: 'doc' },
    live_drive: 'test-interaction',
    rounds: [{ ...approved.rounds[0], drive: { passed: true, omitted: false, proofs: [] } }],
  }
  assert.equal(result('verified', full).label, 'Sprint concluded')
  assert.equal(result('running', { ...full, stage: 'concluding' }).label, 'PLN concluding')
  assert.equal(result('blocked', { ...full, stage: 'concluding' }).label, 'Conclusion blocked')
  assert.equal(concluded({ kind: 'build', status: 'verified', delivery: full }), false)
  assert.equal(concluded({ kind: 'sprint', status: 'cancelled', delivery: full }), false)
  for (const delivery of [
    { ...full, rounds: approved.rounds },
    { ...full, conclusion: null },
    { ...full, plan: null },
    { ...full, rounds: [{ ...full.rounds[0], drive: { passed: false, omitted: false, proofs: [] } }] },
  ]) assert.equal(result('verified', delivery).status, 'blocked')
})

test('a mini-sprint ends with PLN\'s summary, and one from before with REV\'s approval', () => {
  const mini: Delivery = { ...approved, planner: reviewer, agreed: true, stage: 'concluded',
    conclusion: { planner: reviewer, summary: 'Totals round to cents.' } }
  assert(concluded({ kind: 'build', status: 'verified', delivery: mini }))
  assert.equal(result('verified', mini, false, 'build').label, 'Mini-sprint concluded')
  assert.equal(result('verified', { ...mini, conclusion: null }, false, 'build').label, 'Conclusion incomplete')
  assert.equal(result('verified', approved, false, 'build').label, 'Review approved')
  assert.equal(turnCount(1, plannerOf(mini)), 9)
  assert.equal(turnText(0, 'concludes'), 'Up to 3 model turns')
})

test('turn counts are exact without repair and typical with it, and each live DEV session is scoped to its exact candidate', () => {
  assert.deepEqual([turnCount(0, false), turnCount(1, false), turnCount(0, true), turnCount(1, true)], [2, 8, 4, 10])
  assert.equal(turnCount(1, true, 10), 19)
  assert.equal(turnText(0, true, 3), 'Up to 6 model turns')
  assert.equal(turnText(1, true, 3), 'About 12 model turns for a typical 4 review rounds')
  assert.equal(liveRound({ ...approved, stage: 'development', rounds: [] }), 1)
  assert.equal(liveRound({ ...approved, stage: 'repair' }), 2)
  assert.equal(liveRound({ ...approved, stage: 'repair', rounds: [...approved.rounds, ...approved.rounds] }), 3)
})

test('an approved candidate that fails in use is named as that', () => {
  const used = (result: 'failed' | 'production'): Delivery => ({ ...approved, stage: 'changes_requested', rounds: [{ ...approved.rounds[0],
    verified: { lead: reviewer, summary: 's', criteria: [{ criterion: 'Shows', result }] } }] })
  assert.equal(result('blocked', used('failed')).label, 'Verification failed')
  assert.equal(result('blocked', used('production')).label, 'Changes requested')
})

test('only an explicit reviewer verdict can be labeled a stall or rejection', () => {
  const last = approved.rounds[0]
  assert.equal(result('blocked', { ...approved, stage: 'stalled', rounds: [{ ...last, verdict: 'stalled' }] }).label, 'REV stalled')
  assert.equal(result('failed', { ...approved, stage: 'failed', rounds: [{ ...last, verdict: 'failed' }] }).label, 'REV rejected')
  assert.equal(result('blocked', { ...approved, stage: 'stalled' }).label, 'Blocked')
  assert.equal(result('failed', { ...approved, stage: 'failed' }).label, 'Failed')
})

test('A step on a fallback says why', () => {
  assert.equal(routeWhy('Primary usage reached 90%. Using your fallback.'), 'fallback at the reserve')
  assert.equal(routeWhy('Codex sol is at 90% usage or more. Using Claude Code opus, the next fallback.'), 'fallback at the reserve')
  assert.equal(routeWhy('Codex sol is not available. Using Claude Code opus, the next default.'), 'fallback')
  assert.equal(routeWhy('Primary usage unavailable. Kept the chosen lead.'), '')
})

test('board titles keep bracketed text and complete labels, including a cut-off destination', () => {
  const title = 'Keep [old] before [Feature #4 · Median](?feature=test) and [docs](https://example.test/a_(b)) [draft]'
  const run = { kind: 'sprint', work_ref: { id: 'one', number: 12, title } } as const
  assert.equal(boardTitle(workLabel(run)), 'Sprint #12 · Keep [old] before Feature #4 · Median and docs [draft]')
  assert.equal(boardTitle('Unit 3 · [Use [3] options](help/path) and [more](https://example.test/cut…'), 'Unit 3 · Use [3] options and more')
  assert.equal(boardTitle('One [label]('), 'One label')
  assert.equal(boardTitle('[not a link] (see below) and [unfinished'), '[not a link] (see below) and [unfinished')
  assert.equal(boardTitle('A [doc](<file).pdf> "release copy)") after'), 'A doc after')
  assert.equal(run.work_ref.title, title)
  for (const q of ['#12', 'Median', 'example.test']) assert(matchesWork(q, run))
})

test('filing never outranks current work or actions and never implies success', () => {
  const moved = { root: 'work', history: true, token: 'stop' }
  assert.equal(boardColumn('cancelled', undefined, false), 'Finished')
  for (const status of ['failed', 'blocked'] as const) {
    assert.equal(boardColumn(status, undefined, false), 'Needs attention')
    assert.equal(boardColumn(status, moved, false), 'Finished')
    for (const request of ['question', 'answer', 'merge', 'paused'] as const)
      assert.equal(boardColumn(status, { ...moved, request }, false), 'Needs attention')
  }
  assert.equal(boardColumn('running', moved, false), 'Running')
  assert.equal(boardColumn('running', moved, true), 'Needs attention')
  assert.equal(boardColumn('queued', moved, false), 'Queued')
})

test('compact duration agrees with Review and omits unavailable timing', () => {
  const clock = { started_ms: 1000, ended_ms: 61000, interrupted: false }
  assert.equal(recordedExecution(clock), '1m execution')
  assert.equal(recordedExecution({ ...clock, wait_ms: 2000 }), '58s AI time')
  assert.equal(recordedExecution({ ...clock, ended_ms: 1250 }), '<1s execution')
  for (const missing of [undefined, null, { ...clock, started_ms: null }, { ...clock, ended_ms: null },
    { ...clock, interrupted: true }, { ...clock, ended_ms: 900 }, { ...clock, wait_ms: 70000 }])
    assert.equal(recordedExecution(missing), undefined)
})
