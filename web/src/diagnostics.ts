export const categories = ['timeout', 'upstream', 'database', 'application', 'other'] as const
type Counts = Record<typeof categories[number], number>
export type Snapshot = {
  project_id: string
  observed_at: number
  window_minutes: number
  version: string
  availability: 'up' | 'degraded' | 'down' | 'unknown'
  coverage: 'complete' | 'partial' | 'reset' | 'unknown'
  errors: Counts
}

export const comparison = {
  empty: '',
  first: 'There’s no earlier window to compare.',
  coverage: 'A counter reset or incomplete coverage prevents comparison.',
  duration: 'The windows have different lengths.',
  gap: 'There’s a gap between the windows.',
  overlap: 'The windows overlap.',
  comparable: 'Change = latest minus prior.',
}

export type Summary = {
  project_id: string
  revision: string
  source: 'imported'
  server_time: number
  age_seconds: number | null
  current: Snapshot | null
  previous: Snapshot | null
  comparison: keyof typeof comparison
  delta: Counts | null
}

// The server validates imports. Also keep unexpected response values out of the
// view and the model preview, including on a server/client version mismatch.
export function valid(summary: Summary, project: string) {
  const { current, previous, server_time: now, delta } = summary
  const whole = (n: number, min: number, max: number) => Number.isInteger(n) && n >= min && n <= max
  function validWindow(w: Snapshot) {
    return w.project_id === project && whole(w.observed_at, now - 86399, now) &&
      whole(w.window_minutes, 1, 60) && typeof w.version === 'string' &&
      /^(0|[1-9]\d{0,3})(\.(0|[1-9]\d{0,3})){2}$/.test(w.version) &&
      ['up', 'degraded', 'down', 'unknown'].includes(w.availability) &&
      ['complete', 'partial', 'reset', 'unknown'].includes(w.coverage) &&
      categories.every(key => whole(w.errors[key], 0, 1_000_000))
  }
  if (summary.project_id !== project || summary.source !== 'imported' || !whole(now, 1, 253402300799) ||
      typeof summary.revision !== 'string' || !/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(summary.revision) ||
      typeof summary.comparison !== 'string' || !Object.hasOwn(comparison, summary.comparison)) return false
  if (!current) return summary.comparison === 'empty' && !previous && !delta
  if (!validWindow(current) || summary.age_seconds !== now - current.observed_at) return false
  if (!previous) return summary.comparison === 'first' && !delta
  if (!validWindow(previous) || previous.observed_at >= current.observed_at) return false
  if (summary.comparison !== 'comparable') return !delta && !['first', 'empty'].includes(summary.comparison)
  return current.coverage === 'complete' && previous.coverage === 'complete' &&
    current.window_minutes === previous.window_minutes &&
    current.observed_at - previous.observed_at === current.window_minutes * 60 &&
    !!delta && categories.every(key => delta[key] === current.errors[key] - previous.errors[key])
}

export function utc(seconds: number) {
  return new Date(seconds * 1000).toISOString().slice(0, 19).replace('T', ' ') + ' UTC'
}

export function age(seconds: number) {
  if (seconds < 60) return seconds + 's'
  const minutes = Math.floor(seconds / 60)
  return (minutes >= 60 ? Math.floor(minutes / 60) + 'h ' : '') + minutes % 60 + 'm'
}

export function signed(value: number) {
  return (value > 0 ? '+' : '') + value
}

export function question(report: Summary) {
  function describe(label: string, w: Snapshot) {
    return [
      `${label} · ${w.window_minutes} min ending ${utc(w.observed_at)}`,
      `Reported version ${w.version} · availability ${w.availability} · coverage ${w.coverage}`,
      categories.map(key => key + ' ' + w.errors[key]).join(', '),
    ].join('\n')
  }
  const lines = [
    'What do these error counts suggest, and what should I check in dev? Use only this report for production evidence. Leave production untouched.',
    `Imported production summary · ${age(report.age_seconds!)} old at ${utc(report.server_time)}. Deployment unverified.`,
    describe('Latest', report.current!),
  ]
  if (report.previous) lines.push(describe('Prior', report.previous))
  lines.push(report.delta
    ? 'Change (latest minus prior) · ' + categories.map(key => key + ' ' + signed(report.delta![key])).join(', ')
    : 'No comparison. ' + comparison[report.comparison])
  return lines.join('\n\n')
}

export function example(report: Summary) {
  return JSON.stringify({
    project_id: report.project_id, observed_at: report.server_time, window_minutes: 15,
    version: '2.4.0', availability: 'degraded', coverage: 'complete',
    errors: { timeout: 12, upstream: 2, database: 0, application: 3, other: 0 },
  } satisfies Snapshot, null, 2)
}
