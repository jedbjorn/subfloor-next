import type { Run, WorkRefs, WorkUnit } from './api'
import { unitLabel } from './delivery.ts'

export interface Forecast {
  at_ms: number
  wait_ms?: number
  low_seconds: number
  high_seconds: number
  samples: number
  mixed_routes: boolean
  actual_seconds: number | null
  result: 'early' | 'within' | 'late' | null
}

const phases = {
  planning: 'PLN plan', development: 'DEV build', checking: 'Check', driving: 'Live drive',
  review: 'REV review', repair: 'DEV repair', concluding: 'PLN conclusion',
  jobs: 'Background jobs', followup: 'DEV follow-up',
}

export interface Step {
  stage: keyof typeof phases
  round: number
  unit?: number
  kind?: 'report' | 'build'
  state: 'done' | 'active' | 'pending' | 'stopped' | 'skipped'
  started_ms: number | null
  ended_ms: number | null
  wait_ms?: number
}

export interface Timing {
  queued_ms: number
  started_ms: number | null
  ended_ms: number | null
  wait_ms?: number
  waiting_at_ms?: number
  waiting_until_ms?: number
  interrupted: boolean
  ahead: number | null
  steps: Step[]
  samples: number
  mixed_routes: boolean
  last_seconds: number | null
  initial: Forecast | null
  planner: Forecast | null
  refined: Forecast | null
}

export interface TimedRun extends WorkRefs {
  id: string
  conversation_id: string
  kind: 'build' | 'sprint'
  title: string
  workload: string | null
  started_ms?: number
  ended_ms: number
  wait_ms?: number
  seconds: number
  initial: Forecast | null
  planner: Forecast | null
}

export function phase(step: Step, units?: WorkUnit[]) {
  const name = phases[step.stage]
  if (step.unit) return unitLabel(step.unit, units) + (step.kind === 'report' ? ' · Read-only report' : '')
  if (step.stage === 'repair') return name + ' ' + (step.round - 1)
  if (step.round > 1 && step.stage !== 'concluding') return name + ' · Round ' + step.round
  return name
}

export function duration(seconds: number) {
  if (seconds > 0 && seconds < 1) return '<1s'
  const s = Math.round(seconds)
  const hours = Math.floor(s / 3600)
  const minutes = Math.floor(s / 60) % 60
  const rest = s % 60
  if (hours) return hours + 'h' + (minutes ? ' ' + minutes + 'm' : '')
  if (minutes) return minutes + 'm' + (rest ? ' ' + rest + 's' : '')
  return rest + 's'
}

export function interval(start: number | null, end: number | null, waitMs = 0) {
  if (start === null || end === null || end < start) return '—'
  return duration(Math.max(0, end - start - waitMs) / 1000)
}

// wait_ms already includes time through the server snapshot. Extend it only
// until expiry, and replace this projection on the next private update.
export function liveWait(timing: Pick<Timing, 'waiting_at_ms' | 'waiting_until_ms'>, now: number | null) {
  const { waiting_at_ms: at, waiting_until_ms: until } = timing
  if (now === null || at === undefined || until === undefined) return { extra: 0, paused: false }
  return { extra: Math.max(0, Math.min(now, until) - at), paused: now < until }
}

function range(left: string, right: string) {
  return left === right ? left : left + '–' + right
}

export function estimate(forecast: Forecast) {
  return range(duration(forecast.low_seconds), duration(forecast.high_seconds))
}

export function modelHistory(samples: number, mixed: boolean) {
  return samples + (samples === 1 ? ' run' : ' runs') + (mixed ? ' · Across model routes' : '')
}

// A forecast's origin and AI duration stay frozen. Only the projected wall
// clock includes the time spent waiting since that particular origin.
function shifted(forecast: Forecast, extra: number) {
  return forecast.at_ms + (forecast.wait_ms ?? 0) + extra
}

export function exceeded(forecast: Forecast, now: number, extra = 0) {
  return now > shifted(forecast, extra) + forecast.high_seconds * 1000
}

export function remaining(forecast: Forecast, now: number, extra: number) {
  const spent = Math.max(0, now - shifted(forecast, extra)) / 1000
  return range(duration(Math.max(0, forecast.low_seconds - spent)), duration(Math.max(0, forecast.high_seconds - spent)))
}

// Only reviewed deliveries share one timer across the whole run. The worker
// starts it just after dispatch, so the clock time of the limit is approximate.
export function runLimit(run: Pick<Run, 'delivery' | 'status' | 'timing' | 'cancel_requested' | 'job_parent'>, host: number) {
  const { delivery, timing } = run
  if (!delivery || run.status !== 'running' || run.cancel_requested || run.job_parent ||
      !timing || timing.interrupted || timing.started_ms === null || timing.ended_ms !== null) return null
  // Older deliveries may have no saved limit, or deserialize it as zero.
  const seconds = Math.min(host, delivery.timeout_seconds || host)
  const at_ms = timing.started_ms + seconds * 1000
  return Number.isFinite(new Date(at_ms).getTime()) ? { seconds, at_ms } : null
}

export type RunLimit = ReturnType<typeof runLimit>

export function beyondLimit(forecast: Forecast, limit: RunLimit, extra = 0) {
  if (!limit) return null
  const remaining = (limit.at_ms - shifted(forecast, extra)) / 1000
  if (forecast.low_seconds > remaining) return 'all'
  return forecast.high_seconds > remaining ? 'part' : null
}

const minute = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' })
const zoned = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit', timeZoneName: 'shortOffset' })
const second = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit', second: '2-digit' })
const day = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short' })

export function stepTime(ms: number, origin: number) {
  return (day.format(ms) === day.format(origin) ? '' : day.format(ms) + ' ') + second.format(ms)
}

// Label dates relative to the live server clock, even after the initial
// window expired yesterday. Include offsets when a local hour repeats.
export function clockRange(origin: number, from: number, to = from) {
  const prefix = day.format(from) === day.format(origin) ? '' : day.format(from) + ' '
  const differentDay = day.format(from) !== day.format(to)
  const offset = new Date(from).getTimezoneOffset()
  const differentZone = offset !== new Date(origin).getTimezoneOffset() || offset !== new Date(to).getTimezoneOffset()
  if (!differentDay && !differentZone) return prefix + minute.formatRange(from, to)
  const time = differentZone ? zoned : minute
  return prefix + range(time.format(from), (differentDay ? day.format(to) + ' ' : '') + time.format(to))
}

export function finishWindow(forecast: Forecast, now = forecast.at_ms, extra = 0) {
  const origin = shifted(forecast, extra)
  return clockRange(now, origin + forecast.low_seconds * 1000, origin + forecast.high_seconds * 1000)
}

export function originalWindow(forecast: Forecast, now: number) {
  return clockRange(now, forecast.at_ms + forecast.low_seconds * 1000, forecast.at_ms + forecast.high_seconds * 1000)
}

export function serverTime(epoch: number, receivedAt: number, tick: number) {
  return epoch + Math.max(0, tick - receivedAt)
}

function median(values: number[]) {
  const sorted = values.sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2
}

// Recover the server's whole milliseconds before taking midpoints and
// medians. A one-second difference should never round down to the neutral band.
function milliseconds(seconds: number) {
  return Math.round(seconds * 1000)
}

export function medianExecution(runs: TimedRun[]) {
  return runs.length ? median(runs.map(run => milliseconds(run.seconds))) / 1000 : null
}

export function typicalFinish(bias: number) {
  if (Math.abs(bias) < 1) return 'Median finish within 1s of midpoint'
  return 'Typically ' + duration(Math.abs(bias)) + (bias < 0 ? ' sooner' : ' later') + ' than midpoint'
}

export function tally(runs: TimedRun[], source: 'initial' | 'planner') {
  const results = { early: 0, within: 0, late: 0, total: 0 }
  const errors: number[] = []
  for (const run of runs) {
    const forecast = run[source]
    if (!forecast?.result || forecast.actual_seconds === null) continue
    results[forecast.result]++
    results.total++
    const midpoint = (milliseconds(forecast.low_seconds) + milliseconds(forecast.high_seconds)) / 2
    errors.push(milliseconds(forecast.actual_seconds) - midpoint)
  }
  const miss = errors.length ? median(errors.map(Math.abs)) / 1000 : null
  const bias = errors.length >= 5 ? median(errors) / 1000 : null
  return { ...results, miss, bias }
}
