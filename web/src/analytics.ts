// The arithmetic of Global settings → Token analytics, ported from the v1
// Manager's page. The server sends one session per seat, chat, harness and
// day; all day grouping here is in the browser's local time.

/** What one seat of one chat did with one harness on one day. */
export interface Session {
  chat: string
  project: string
  project_name: string
  /** The seat, such as DEV 2. None for research started outside a chat. */
  shell: string | null
  harness: string | null
  models: string | null
  title: string | null
  status: 'ok' | 'partial' | 'no_usage'
  /** The harness's own session, where it is recorded. */
  session: string | null
  started: number
  ended: number
  input: number | null
  output: number | null
  cache_read: number | null
  cache_write: number | null
  reasoning: number | null
  /** When its turns worked, as [from, to] in milliseconds. */
  spans: [number, number][]
}
export interface Panel { total: number; items: { number: number | null; project: string; title: string | null }[] }
export interface Analytics {
  project_count: number
  projects: { id: string; name: string }[]
  harnesses: string[]
  models: string[]
  older: boolean
  sessions: Session[]
  favorites: { role: string; model: string; sessions: number }[]
  panels: { features?: Panel; specs?: Panel; docs?: Panel }
}

export const classes = [
  ['input', 'Input'], ['output', 'Output'], ['cache_read', 'Cache read'],
  ['cache_write', 'Cache write'], ['reasoning', 'Reasoning'],
] as const
export type TokenClass = typeof classes[number][0]
/** One token class, the agents per day, or the total. */
export type Measure = TokenClass | 'agents' | null

export const ranges = [['1W', 7], ['1M', 30], ['3M', 90], ['6M', 180]] as const
/** Raw sums tokens. Av. / Shell divides by the shells active that day; Shell
 * Hours by the hours they worked. */
export const modes = [['raw', 'Raw'], ['avg', 'Av. / Shell'], ['hours', 'Shell Hours']] as const
export type Mode = typeof modes[number][0]

export const tokens = (n: number | null | undefined) => n == null ? '—'
  : n >= 1e9 ? (n / 1e9).toFixed(1) + 'B'
  : n >= 1e6 ? (n / 1e6).toFixed(1) + 'M'
  : n >= 1e3 ? (n / 1e3).toFixed(1) + 'k' : String(Math.round(n))

/** Reasoning is part of output, so it is not added again. */
export const total = (s: Session) => (s.input ?? 0) + (s.output ?? 0) + (s.cache_read ?? 0) + (s.cache_write ?? 0)
const amount = (s: Session, measure: Measure) => measure && measure !== 'agents' ? s[measure] ?? 0 : total(s)

export function dayKey(ms: number) {
  const d = new Date(ms)
  return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`
}

/** `fn` for every local day of [from, to), with the hours that fall on it. */
function splitDays(from: number, to: number, fn: (key: string, hours: number) => void) {
  const d = new Date(from)
  d.setHours(0, 0, 0, 0)
  while (d.getTime() < to) {
    const next = new Date(d)
    next.setDate(next.getDate() + 1)
    fn(dayKey(d.getTime()), (Math.min(to, next.getTime()) - Math.max(from, d.getTime())) / 36e5)
    d.setTime(next.getTime())
  }
}

export interface Bucket {
  date: Date
  /** None in Shell Hours on a day with no recorded hours: it has no rate. */
  value: number | null
  /** Shell Hours: the day's matched tokens and hours. */
  tokens: number
  hours: number
  unattributed: number
  agents: Set<string>
  projects: Set<string>
}

/** The chart's days, oldest first, ending today. `matched` counts the sessions
 * Shell Hours has turn time for. */
export function buckets(sessions: Session[], days: number, mode: Mode, measure: Measure, now = Date.now()) {
  const list: Bucket[] = []
  const byKey = new Map<string, Bucket>()
  for (let i = days - 1; i >= 0; i--) {
    const date = new Date(now)
    date.setHours(12, 0, 0, 0)
    date.setDate(date.getDate() - i)
    const b: Bucket = { date, value: 0, tokens: 0, hours: 0, unattributed: 0, agents: new Set(), projects: new Set() }
    list.push(b)
    byKey.set(dayKey(date.getTime()), b)
  }
  let matched = 0
  // An agent is one shell of one project, active on every day its sessions
  // touch. A session with no shell is counted apart, never guessed into one.
  for (const s of sessions) {
    const last = dayKey(s.ended)
    const d = new Date(s.started)
    d.setHours(12, 0, 0, 0)
    for (; d.getTime() <= s.ended || dayKey(d.getTime()) === last; d.setDate(d.getDate() + 1)) {
      const b = byKey.get(dayKey(d.getTime()))
      if (!b) continue
      b.projects.add(s.project)
      if (s.shell) b.agents.add(s.project + '/' + s.shell)
      else b.unattributed += 1
    }
  }
  if (measure === 'agents') {
    for (const b of list) b.value = b.agents.size
  } else if (mode === 'hours') {
    // A session's tokens spread over the days of its own turns. A shell's
    // stretch of time counts once, however many sessions share it.
    const counted = new Set<string>()
    for (const s of sessions) {
      if (!s.shell) continue
      const share = new Map<string, number>()
      let all = 0
      for (const [from, to] of s.spans) {
        splitDays(from, to, (key, hours) => {
          share.set(key, (share.get(key) ?? 0) + hours)
          all += hours
        })
      }
      if (!all) continue
      matched += 1
      for (const [key, hours] of share) {
        const b = byKey.get(key)
        if (b) b.tokens += amount(s, measure) * hours / all
      }
      for (const [from, to] of s.spans) {
        const id = `${s.project}/${s.shell}/${from}/${to}`
        if (counted.has(id)) continue
        counted.add(id)
        splitDays(from, to, (key, hours) => { const b = byKey.get(key); if (b) b.hours += hours })
      }
    }
    for (const b of list) b.value = b.hours ? b.tokens / b.hours : null
  } else {
    for (const s of sessions) {
      if (mode === 'avg' && !s.shell) continue
      const b = byKey.get(dayKey(s.started))
      if (b) b.value! += amount(s, measure)
    }
    // Per shell: the day's tokens over the agents active that day.
    if (mode === 'avg') for (const b of list) b.value = b.agents.size ? b.value! / b.agents.size : 0
  }
  return { buckets: list, matched }
}

/** The figures on the cards, over the loaded days. A class nothing reported
 * stays null, which hides the Reasoning card. */
export function totals(sessions: Session[], days: number, mode: Mode, now = Date.now()) {
  const counted = mode === 'avg' ? sessions.filter(s => s.shell) : sessions
  const shells = new Set(counted.map(s => s.project + '/' + s.shell)).size
  const worked = mode === 'hours' ? buckets(sessions, days, mode, null, now) : undefined
  const hours = worked?.buckets.reduce((sum, b) => sum + b.hours, 0) ?? 0
  const value = {} as Record<TokenClass, number | null>
  for (const [key] of classes) {
    let sum = counted.reduce<number | null>((t, s) => s[key] == null ? t : (t ?? 0) + s[key]!, null)
    if (mode === 'avg' && sum != null) sum = shells ? sum / shells : 0
    if (mode === 'hours' && sum != null) {
      sum = hours ? buckets(sessions, days, mode, key, now).buckets.reduce((t, b) => t + b.tokens, 0) / hours : null
    }
    value[key] = sum
  }
  return { value, shells, hours, unmatched: sessions.length - (worked?.matched ?? 0) }
}

/** The next 1, 2, 5 or 10 above the largest value: the top of the chart. */
export function niceMax(v: number) {
  if (v <= 0) return 1
  const p = Math.pow(10, Math.floor(Math.log10(v)))
  for (const s of [1, 2, 5, 10]) if (v <= s * p) return s * p
  return 10 * p
}

/** A smooth line through the points that never overshoots them. */
export function monotonePath(pts: [number, number][]) {
  if (pts.length < 2) return ''
  const n = pts.length
  const dx: number[] = [], dy: number[] = [], m: number[] = []
  for (let i = 0; i < n - 1; i++) {
    dx.push(pts[i + 1][0] - pts[i][0])
    dy.push(pts[i + 1][1] - pts[i][1])
    m.push(dy[i] / (dx[i] || 1))
  }
  const t = [m[0]]
  for (let i = 1; i < n - 1; i++) {
    t.push(m[i - 1] * m[i] <= 0 ? 0
      : 3 * (dx[i - 1] + dx[i]) / ((2 * dx[i] + dx[i - 1]) / m[i - 1] + (dx[i] + 2 * dx[i - 1]) / m[i]))
  }
  t.push(m[n - 2])
  let d = `M${pts[0][0]},${pts[0][1]}`
  for (let i = 0; i < n - 1; i++) {
    const h = dx[i] / 3
    d += `C${pts[i][0] + h},${pts[i][1] + h * t[i]} ${pts[i + 1][0] - h},${pts[i + 1][1] - h * t[i + 1]} ${pts[i + 1][0]},${pts[i + 1][1]}`
  }
  return d
}
