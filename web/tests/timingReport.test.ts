import { test } from 'node:test'
import assert from 'node:assert/strict'
import { tally, type TimedRun, type Forecast } from '../src/timing.ts'
import { filterTiming, timingCSV } from '../src/timingReport.ts'

const start = Date.UTC(2026, 11, 20, 23, 59, 0, 575)
const prediction: Forecast = {
  at_ms: start, low_seconds: 110.001, high_seconds: 140.001, actual_seconds: 125.125,
  samples: 9, mixed_routes: true, result: 'within',
}
const measured: TimedRun = {
  id: '36a0b83b-f8fd-4681-b749-a82bea0e5c4d',
  conversation_id: 'fa14686d-35a1-44b7-806c-4466e1d3acc8',
  title: '=private(),\r\n+secret', kind: 'sprint', workload: 'medium', ended_ms: start + 125125,
  seconds: 125.125, initial: prediction, planner: {
    at_ms: start + 25125, low_seconds: 120, high_seconds: 300, actual_seconds: 100,
    samples: 0, mixed_routes: false, result: 'early',
  },
}

test('combined timing filters use exact presets and preserve unconfigured and question-preset Builds', () => {
  const quick: TimedRun = { ...measured, kind: 'build', workload: 'quick', planner: null }
  const big: TimedRun = { ...measured, workload: 'big', initial: { ...prediction, result: 'late', actual_seconds: 181 } }
  const runs = [measured, big, quick, { ...quick, workload: 'question' }, { ...quick, workload: 'quick-fix' },
    { ...quick, workload: 'medium' }, { ...quick, workload: null }]
  assert.deepEqual(filterTiming(runs, '', ''), runs)
  assert.deepEqual(filterTiming(runs, 'sprint', 'medium'), [measured])
  assert.deepEqual(filterTiming(runs, 'build', 'question'), [runs[3]])
  assert.deepEqual(filterTiming(runs, 'sprint', 'quick'), [])
  assert.deepEqual(filterTiming(runs, '', 'medium'), [measured, runs[5]])
  assert.deepEqual(filterTiming(runs, '', 'other'), [runs[4], runs[6]])
  assert.deepEqual(filterTiming(runs, 'build', 'quick'), [quick])
  assert.equal(tally(filterTiming(runs, 'sprint', ''), 'initial').late, 1)
  assert.equal(tally(filterTiming(runs, '', 'medium'), 'planner').early, 1)
  assert.equal(tally(filterTiming(runs, 'sprint', 'medium'), 'initial').within, 1)
  assert.equal(tally(filterTiming(runs, '', 'big'), 'initial').miss, 55.999)
})

test('timing CSV records exact seconds, distinct UTC forecast origins and results, including sample zero', () => {
  const csv = timingCSV([measured])
  const [header, row, end] = csv.split('\r\n')
  assert.equal(end, '')
  assert.equal(header.split(',').length, 21)
  assert.deepEqual(row.split(','), [
    measured.id, 'sprint', 'medium', '2026-12-20T23:59:00.575Z', '2026-12-21T00:01:05.700Z', '125.125',
    '2026-12-20T23:59:00.575Z', '110.001', '140.001', '125.125', 'within', '9', 'true',
    '2026-12-20T23:59:25.700Z', '120', '300', '100', 'early', '0', 'false', '0',
  ])
  assert.equal(csv.includes(measured.conversation_id), false)
  assert.doesNotMatch(csv, /private|secret/)
})

test('timing CSV leaves missing predictions blank, keeps zeros and ignores spreadsheet formulas', () => {
  const cold = { ...measured, workload: null, planner: null, initial: null, seconds: 0 }
  const zero: Forecast = { ...prediction, result: 'late', low_seconds: 0, high_seconds: 0 }
  const malicious = {
    ...measured, id: '+private', kind: '@secret', workload: ' =private,\r\n-1',
    initial: { ...prediction, samples: '=private', mixed_routes: '-private', result: '+private' },
    planner: null, login: 'secret', token: 'secret',
  } as unknown as TimedRun
  const csv = timingCSV([cold, { ...measured, initial: zero }, malicious])
  const [header, first, second, third, end] = csv.split('\r\n').map(line => line.split(','))
  assert.equal(first[5], '0')
  assert.deepEqual(first.slice(6,20), Array(14).fill(''))
  assert.equal(second[header.indexOf('history_low_seconds')], '0')
  assert.equal(second[header.indexOf('history_result')], 'late')
  assert.deepEqual(third.slice(0, 3), ['', '', 'other'])
  assert.deepEqual(third.slice(10, 13), ['', '', ''])
  assert.deepEqual(end, [''])
  assert.doesNotMatch(csv, /secret|private|(?:^|,|\r\n)[=+@-]/)
})

test('operator wait is additional to AI time and both UTC endpoints survive a cold start', () => {
  const run = { ...measured, started_ms: start - 10025, wait_ms: 10025, initial: null, planner: null,
    work_ref: {id: measured.id, number: 12, title: 'Private work label'}, answers: ['Private decision'] }
  const csv = timingCSV([run])
  const [header, record] = csv.split('\r\n').map(line => line.split(','))
  assert.equal(record[header.indexOf('started_utc')], new Date(start - 10025).toISOString())
  assert.equal(record[header.indexOf('ended_utc')], new Date(run.ended_ms).toISOString())
  assert.equal(record[header.indexOf('total_seconds')], '125.125')
  assert.equal(record[header.indexOf('operator_wait_seconds')], '10.025')
  assert.doesNotMatch(csv, /private|secret/i)
})
