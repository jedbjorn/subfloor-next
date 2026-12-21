import { test } from 'node:test'
import assert from 'node:assert/strict'
import { beyondLimit, duration, estimate, exceeded, finishWindow, interval, medianExecution, modelHistory,
  liveWait, originalWindow, phase, remaining, runLimit, serverTime, tally, typicalFinish,
  type Forecast, type TimedRun } from '../src/timing.ts'
import type { Delivery } from '../src/api.ts'

const start = Date.UTC(2026, 11, 20, 23, 55)
const history: Forecast = {
  at_ms: start, low_seconds: 160, high_seconds: 300, actual_seconds: null,
  samples: 5, mixed_routes: false, result: null,
}

test('rebase each server snapshot with a monotonic tick, ignoring the device calendar and queue', () => {
  const queued = start - 7200000
  assert.equal(interval(queued, start), '2h')
  assert.equal(interval(start, serverTime(start + 45000, 1200, 17200)), '1m 1s')
  assert.equal(interval(start, serverTime(start + 120000, 90000, 90000)), '2m')
  assert.equal(interval(start, null), '—')
  assert.equal(interval(null, start), '—')
  assert.equal(interval(start, queued), '—')
  assert.equal(duration(0.601), '<1s')
})

test('fixed initial range, inclusive high boundary and independent repair overrun', () => {
  const high = start + 300000
  const repair = { ...history, at_ms: high, low_seconds: 30, high_seconds: 60 }
  assert.equal(estimate(history), '2m 40s–5m')
  const original = finishWindow(history)
  assert.equal(exceeded(history, high), false)
  assert.equal(exceeded(history, high + 1), true)
  assert.equal(exceeded(repair, high + 1), false)
  assert.equal(exceeded(repair, high + 60001), true)
  assert.equal(finishWindow(history), original)
  assert.match(modelHistory(5, true), /Across model routes/)
  assert.equal(modelHistory(1, false), '1 run')
})

test('answer wait freezes AI clocks, then moves the projected finish inside an unchanged wall budget', () => {
  const pending = { waiting_at_ms: start + 90000, waiting_until_ms: start + 210000 }
  const initial = { ...history, wait_ms: 30000 }
  const budget = { at_ms: start + 360000, seconds: 360 }
  assert.deepEqual(liveWait({}, start), { extra: 0, paused: false })
  assert.deepEqual(liveWait(pending, null), { extra: 0, paused: false })
  for (const now of [start + 90000, start + 180000]) {
    const { extra, paused } = liveWait(pending, now)
    assert.ok(paused)
    assert.equal(interval(start, now, initial.wait_ms + extra), '1m')
    assert.equal(remaining(initial, now, extra), '1m 40s–4m')
    assert.equal(originalWindow(initial, now), finishWindow(history, now))
    assert.equal(beyondLimit(initial, budget, extra), extra ? 'part' : null)
  }
  assert.deepEqual(liveWait(pending, start + 500000), { extra: 120000, paused: false })
  const resumed = { ...initial, wait_ms: 120000 }
  assert.equal(finishWindow(resumed), finishWindow({ ...history, at_ms: start + 120000 }))
  assert.equal(exceeded(resumed, start + 420000), false)
  assert.equal(exceeded(resumed, start + 420001), true)
  assert.equal(interval(start, start + 1, 2000), '0s')
})

test('UTC midnight finish windows include the new day in the local clock format', async () => {
  const previous = process.env.TZ
  try {
    process.env.TZ = 'UTC'
    // Fresh formatters, as on a phone in this time zone.
    const { finishWindow, stepTime } = await import('../src/timing.ts?utc')
    const minute = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' })
    assert.match(finishWindow(history), /21/)
    assert.match(stepTime(start + 300000, start), /21/)
    assert.ok(finishWindow(history).endsWith(minute.format(start + 300000)))
    assert.equal(finishWindow({ ...history, low_seconds: 60, high_seconds: 60 }), minute.format(start + 60000))
    // Both endpoints are yesterday by the time the window is missed.
    assert.match(finishWindow({ ...history, high_seconds: 180 }, start + 310000), /20/)
    assert.match(finishWindow({ ...history, low_seconds: 300, high_seconds: 420 }), /21/)
  } finally {
    if (previous === undefined) delete process.env.TZ
    else process.env.TZ = previous
  }
})

test('local finish windows disambiguate a repeated hour and an offset change before the window', async () => {
  const previous = process.env.TZ
  try {
    process.env.TZ = 'America/New_York'
    const { clockRange } = await import('../src/timing.ts?new-york')
    const first = Date.UTC(2026, 10, 1, 5, 45)
    const second = Date.UTC(2026, 10, 1, 6, 15)
    const zoned = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit', timeZoneName: 'shortOffset' })
    assert.equal(clockRange(first, first, second), zoned.format(first) + '–' + zoned.format(second))
    assert.equal(clockRange(first, second), zoned.format(second))
  } finally {
    if (previous === undefined) delete process.env.TZ
    else process.env.TZ = previous
  }
})

test('only live reviewed deliveries share a limit from dispatch across every later forecast', () => {
  const timing = { queued_ms: start - 500000, started_ms: start, ended_ms: null, interrupted: false, ahead: null,
    steps: [], samples: 5, mixed_routes: false, last_seconds: 60, initial: history, planner: null, refined: null }
  const run = { status: 'running' as const, delivery: { timeout_seconds: 300 } as Delivery, timing,
    cancel_requested: false, job_parent: null }
  const limit = runLimit(run, 600)
  assert.deepEqual(limit, { seconds: 300, at_ms: start + 300000 })
  assert.deepEqual(runLimit(run, 200), { seconds: 200, at_ms: start + 200000 })
  assert.deepEqual(runLimit({ ...run, delivery: {} as Delivery }, 300), limit)
  assert.deepEqual(runLimit({ ...run, delivery: { timeout_seconds: 0 } as Delivery }, 300), limit)
  assert.equal(runLimit({ ...run, delivery: null }, 30), null)
  assert.equal(runLimit({ ...run, delivery: {} as Delivery }, Number.MAX_SAFE_INTEGER), null)
  assert.equal(runLimit({ ...run, status: 'queued' }, 30), null)
  assert.equal(runLimit({ ...run, status: 'verified' }, 30), null)
  assert.equal(runLimit({ ...run, job_parent: 'original' }, 30), null)
  assert.equal(runLimit({ ...run, cancel_requested: true }, 30), null)
  assert.equal(runLimit({ ...run, timing: { ...timing, started_ms: null } }, 30), null)
  assert.equal(runLimit({ ...run, timing: { ...timing, interrupted: true } }, 30), null)
  assert.equal(beyondLimit(history, null), null)
  assert.equal(beyondLimit(history, limit), null)
  assert.equal(beyondLimit({ ...history, at_ms: start + 1 }, limit), 'part')
  assert.equal(beyondLimit({ ...history, at_ms: start + 140000 }, limit), 'part')
  assert.equal(beyondLimit({ ...history, at_ms: start + 140001 }, limit), 'all')
})

test('compare server judgments per source without guessing results for cold or stopped runs', () => {
  const run: TimedRun = { id: 'one', conversation_id: 'thread', kind: 'sprint', title: 'Add fees',
    ended_ms: start + 360000, workload: 'medium', seconds: 360, initial: null, planner: null }
  const timed: TimedRun = { ...run, initial: { ...history, result: 'late', actual_seconds: 360 },
    planner: { ...history, samples: 0, at_ms: start + 60000, actual_seconds: 300, result: 'within' } }
  const runs = [run, timed, { ...run, initial: history }]
  assert.deepEqual(tally(runs, 'initial'), { early: 0, within: 0, late: 1, total: 1, miss: 130, bias: null })
  assert.deepEqual(tally(runs, 'planner'), { early: 0, within: 1, late: 0, total: 1, miss: 70, bias: null })
  assert.equal(tally([run], 'initial').miss, null)
  const early: TimedRun = { ...run, initial: { ...history, result: 'early', actual_seconds: 90 } }
  assert.equal(tally([...runs, early], 'initial').miss, 135)
  const exact: TimedRun = { ...run, initial: { ...history, result: 'within', actual_seconds: 230 } }
  assert.equal(tally([...runs, early, exact], 'initial').miss, 130)
  const repair = { state: 'active', round: 3, started_ms: start, ended_ms: null } as const
  assert.equal(phase({ ...repair, stage: 'repair' }), 'DEV repair 2')
  assert.equal(phase({ ...repair, stage: 'checking' }), 'Check · Round 3')
})

test('direction needs five matched estimates per source and keeps their separate origins', () => {
  const runs: TimedRun[] = [151, 155, 175, 193, 224].map(seconds => ({
    id: String(seconds), kind: 'sprint', conversation_id: 'thread', title: '', workload: 'medium',
    seconds, ended_ms: start + seconds * 1000,
    initial: { ...history, low_seconds: 100, result: 'within', actual_seconds: seconds },
    planner: { ...history, at_ms: start + 30_000, low_seconds: 60, high_seconds: 180,
      actual_seconds: seconds - 30, result: seconds > 210 ? 'late' : 'within', samples: 0 },
  }))
  const unestimated = { ...runs[0], initial: null, planner: null, seconds: 356 }
  assert.equal(medianExecution([]), null)
  assert.equal(medianExecution(runs), 175)
  assert.equal(medianExecution([...runs, unestimated]), 184)
  assert.equal(tally([...runs.slice(0, 4), unestimated], 'planner').bias, null)
  assert.deepEqual(tally(runs, 'initial'), { early: 0, within: 5, late: 0, total: 5, miss: 25, bias: -25 })
  assert.deepEqual(tally(runs, 'planner'), { early: 0, within: 4, late: 1, total: 5, miss: 25, bias: 25 })
  assert.equal(typicalFinish(-25), 'Typically 25s sooner than midpoint')
  assert.equal(typicalFinish(25), 'Typically 25s later than midpoint')
})

test('balanced misses can have a near-zero signed median despite large absolute errors', () => {
  const runs: TimedRun[] = [100, 120, 130, 330, 340, 360].map(seconds => ({
    id: String(seconds), kind: 'build', conversation_id: 'thread', title: '', workload: 'quick',
    seconds, ended_ms: start + seconds * 1000, planner: null,
    initial: { ...history, actual_seconds: seconds, result: seconds < 160 ? 'early' : 'late' },
  }))
  assert.deepEqual(tally(runs, 'initial'), { early: 3, within: 0, late: 3, total: 6, miss: 110, bias: 0 })
  for (const value of [-0.999, 0, 0.00001, 0.999]) assert.equal(typicalFinish(value), 'Median finish within 1s of midpoint')
  assert.match(typicalFinish(-1), /1s sooner/)
  assert.match(typicalFinish(1), /1s later/)
  const short = runs.map(run => ({ ...run, seconds: 2.002, ended_ms: start + 2002,
    initial: { ...history, actual_seconds: 2.002, low_seconds: 1.001, high_seconds: 1.003, result: 'late' as const } }))
  assert.equal(tally(short, 'initial').bias, 1)
})
