import type { Workload } from './models.svelte'
import type { Forecast, TimedRun } from './timing'

// Missing and unrecognized presets share the same bucket on screen and in CSV.
export function workloadKey(value: string | null): Workload | 'other' {
  switch (value) {
    case 'big':
    case 'medium':
    case 'quick':
    case 'question':
      return value
    default:
      return 'other'
  }
}

export function filterTiming(runs: TimedRun[], kind: string, workload: string) {
  return runs.filter(run => (!kind || run.kind === kind) && (!workload || workloadKey(run.workload) === workload))
}

const measures = ['at_utc', 'low_seconds', 'high_seconds', 'actual_seconds', 'result', 'samples', 'mixed_routes']
const header = ['run_id', 'kind', 'workload', 'started_utc', 'ended_utc', 'total_seconds',
  ...measures.map(field => 'history_' + field), ...measures.map(field => 'pln_' + field), 'operator_wait_seconds']

// Export only fixed codes, UUIDs, numeric measurements and ISO timestamps.
// Neither operator text nor arbitrary strings can become spreadsheet cells.
function numeric(value: number | null) {
  return value !== null && Number.isFinite(value) && value >= 0 ? value : ''
}

function utc(ms: number) {
  return Number.isSafeInteger(ms) && ms >= 0 && ms < Date.UTC(10000, 0) ? new Date(ms).toISOString() : ''
}

function comparison(forecast: Forecast | null) {
  if (!forecast) return measures.map(() => '')
  return [
    utc(forecast.at_ms), numeric(forecast.low_seconds), numeric(forecast.high_seconds),
    numeric(forecast.actual_seconds), ['early', 'within', 'late'].includes(forecast.result ?? '') ? forecast.result : '',
    numeric(forecast.samples), typeof forecast.mixed_routes === 'boolean' ? forecast.mixed_routes : '',
  ]
}

export function timingCSV(runs: TimedRun[]) {
  const rows = runs.map(run => [
    typeof run.id === 'string' && /^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}$/i.test(run.id) ? run.id : '',
    run.kind === 'build' || run.kind === 'sprint' ? run.kind : '', workloadKey(run.workload),
    // Older hosts have no separate wait clock. Keep their cold-start timestamps.
    utc(run.started_ms ?? run.ended_ms - Math.round(run.seconds * 1000) - (run.wait_ms ?? 0)),
    utc(run.ended_ms), numeric(run.seconds),
    ...comparison(run.initial), ...comparison(run.planner), numeric((run.wait_ms ?? 0) / 1000),
  ])
  return [header, ...rows].map(row => row.join(',')).join('\r\n') + '\r\n'
}
