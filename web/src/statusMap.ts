// The one place the app's own state strings become states of the status
// language (lib/ui/status). Screens ask here which state to draw; none of
// them picks a glyph or a colour itself.
import { mostSerious, type StatusState } from './lib/ui/status/states.ts'
import type { JobSummary, ProjectBadge, Status as RunStatus, UnitRun, Verified } from './api'
import type { Level } from './attention'
import type { TestBox } from './environments'

/** What a run row knows beyond its status. */
export type RunView = {
  /** The delivery or timing stage of a running run. */
  stage?: string | null
  /** The workspace is reconnecting: the status is the last one known. */
  stale?: boolean
  stopping?: boolean
  /** The run waits for the owner's answer. */
  question?: boolean
  /** The run waits at a review check-in: the operator decides, nothing failed. */
  checkin?: boolean
  /** The run is paused at a usage limit. */
  held?: boolean
  /** Its finished pull request waits for the person. */
  merge?: boolean
  /** The run waits for its background jobs. */
  jobs?: boolean
  /** An earlier turn in a log: history, with a later turn after it. */
  past?: boolean
}

/**
 * A run. Finished work is quiet. Work that stopped and wants a person is a
 * sign; the same stop in an earlier turn of a log is history, so it is the
 * plain red cross.
 */
export function runState(status: RunStatus, view: RunView = {}): StatusState {
  const live = status === 'queued' || status === 'running'
  if (view.stale && live) return 'offline'
  if (live && view.stopping) return 'waiting'
  if (status === 'running' && (view.question || view.merge)) return 'you'
  if (status === 'blocked' && view.held) return 'waiting'
  if (status === 'blocked' && view.checkin && !view.past) return 'you'
  if (status === 'running' && view.jobs) return 'waiting'
  switch (status) {
    case 'queued': return 'waiting'
    case 'running': return view.stage === 'merging' ? 'waiting' : view.stage === 'review' ? 'review' : view.stage === 'repair' ? 'returned' : 'working'
    case 'complete':
    case 'verified': return 'done'
    case 'cancelled': return 'stopped'
    case 'failed':
    case 'blocked': return view.past ? 'failed' : 'blocked'
  }
}

/** A background job. A failed job is a result to read, not a stop: its turn carries the sign. */
export const jobStates: Record<JobSummary['state'], StatusState> = {
  queued: 'waiting', running: 'working', succeeded: 'done', failed: 'failed',
  cancelled: 'stopped', timed_out: 'failed', lost: 'failed',
}

/** A saved check, a named check or a component test. */
export const checkStates: Record<'passed' | 'failed' | 'blocked' | 'unavailable' | 'pending' | 'running' | 'skipped', StatusState> = {
  unavailable: 'stopped', passed: 'done', failed: 'failed', blocked: 'blocked', pending: 'waiting', running: 'working', skipped: 'stopped',
}

/** What a verification saw of one criterion. */
export const seenStates: Record<Verified['criteria'][number]['result'], [StatusState, string]> = {
  seen: ['done', 'Seen working'], failed: ['failed', 'Failed'],
  flagged: ['warning', 'Flagged'], noted: ['stopped', 'Note'],
  production: ['waiting', 'Only in production'], not_verified: ['stopped', 'Not verified'],
}

/** A project's activity badge in the drawer. Finished work does not ask for the eye. */
export const projectStates: Record<Exclude<ProjectBadge, 'idle'>, StatusState> = {
  attention: 'you', running: 'working', finished: 'done',
}

/** A settings item: amber is a warning where the thing is, red has stopped work. */
export function settingsState(level: Level): StatusState | undefined {
  return level === 'red' ? 'blocked' : level === 'amber' ? 'warning' : undefined
}

/** A project's activity level. */
export function activityState(level: Level): StatusState | undefined {
  return level === 'red' ? 'blocked' : level === 'amber' ? 'you' : level === 'blue' ? 'working'
    : level === 'green' ? 'done' : undefined
}

/** A machine, a device or the server's own link. Offline is amber, never red. */
export const linkState = (online: boolean): StatusState => online ? 'connected' : 'offline'

/** A conversation: what waits for the owner outranks whatever the run is doing. */
export function questionLabel(thread: { question?: string | null; live_question_id?: string | null; open_questions?: number | null }) {
  return thread.live_question_id ? 'Allow a command?' : thread.question ? 'Question for you'
    : thread.open_questions ? thread.open_questions + (thread.open_questions === 1 ? ' question open' : ' questions open') : undefined
}

/**
 * A chat in a history list, by what its latest turn left. A question for the
 * owner is the sign. A turn that failed is history here, so the plain cross:
 * Check in carries the issue while it is new.
 */
export function chatState(chat: { status?: RunStatus | null; paused?: boolean; question?: boolean; open_questions?: number | null }, stale = false):
  { state: StatusState; label: string } | undefined {
  if (!chat.status) return undefined
  if (chat.question || chat.open_questions) return { state: 'you', label: 'Question for you' }
  if (chat.paused) return { state: 'waiting', label: 'Paused · usage limit' }
  const state = runState(chat.status, { stale, past: true })
  const words = { queued: 'Queued', running: 'Working', complete: 'Done', verified: 'Done', cancelled: 'Cancelled',
    failed: 'Failed', blocked: 'Stopped' }[chat.status]
  return { state, label: state === 'offline' ? 'Last known · ' + words : words }
}

/** A work unit inside a sprint. */
export function unitStatus(label: string): StatusState {
  return ({ Done: 'done', Active: 'working', Pending: 'waiting', Stopped: 'stopped', Skipped: 'stopped' } as const)[label] ?? 'waiting'
}

/** A unit that runs side by side with others; `yours`: its merge waits for the person. */
export function unitRunState(unit: UnitRun, yours = false): { state: StatusState; label: string } {
  if (unit.left_out) return { state: 'stopped', label: 'Left out' }
  if (unit.question) return { state: 'you', label: 'Question for you' }
  if (unit.state === 'done') return { state: 'done', label: 'Done' }
  if (unit.state === 'pending') return { state: 'waiting', label: 'Not started' }
  if (unit.state === 'stopped') return unit.status === 'cancelled'
    ? { state: 'stopped', label: 'Cancelled' } : { state: 'blocked', label: 'Stopped' }
  if (unit.kind === 'report') return { state: 'working', label: 'Read-only report' }
  if (unit.status === 'queued') return { state: 'waiting', label: 'Queued' }
  if (unit.status === 'verified') return yours
    ? { state: 'you', label: 'Ready to merge' } : { state: 'waiting', label: 'Approved' }
  if (unit.status === 'blocked') return unit.stage === 'limited'
    ? { state: 'waiting', label: 'Paused' } : { state: 'you', label: 'Waiting for you' }
  const round = ' · round ' + (unit.rounds ?? 1)
  const labels: Record<string, string> = { checking: 'Checking' + round, driving: 'Live drive', review: 'Review' + round,
    repair: 'Repair ' + (unit.rounds ?? 1) }
  return { state: runState('running', { stage: unit.stage }), label: labels[unit.stage ?? ''] ?? 'Building' }
}

/** A live update sent to a running agent. */
export const deliveryStates: Record<'pending' | 'sending' | 'accepted' | 'missed' | 'unconfirmed', StatusState> = {
  pending: 'waiting', sending: 'working', accepted: 'done', missed: 'failed', unconfirmed: 'warning',
}

/** The columns of the sprint board. */
export const columnStates: Record<'Queued' | 'Running' | 'Needs attention' | 'Finished', StatusState> = {
  Queued: 'waiting', Running: 'working', 'Needs attention': 'you', Finished: 'done',
}

/**
 * One status per row. Of several facts about the same row the most serious is
 * drawn with its own words; the name carries the rest after them. A third
 * part is detail, such as when: it is said in the name only, so a sign's
 * label stays short.
 */
export function combine(...items: ([StatusState, string, string?] | undefined | null | false | '' | 0)[]) {
  const list = items.filter(item => !!item) as [StatusState, string, string?][]
  const state = mostSerious(...list.map(([state]) => state))
  if (!state) return undefined
  const first = list.findIndex(item => item[0] === state)
  return { state, label: list[first][1],
    name: [list[first], ...list.filter((_, i) => i !== first)].map(item => item[2] ? item[1] + ' · ' + item[2] : item[1]).join(' · ') }
}

/** A provider CLI, the tailnet link or OpenCode on the server. */
export const connectionStates: Record<'connected' | 'disconnected' | 'missing' | 'unavailable' | 'pending' | 'stopped' | 'configured', StatusState> = {
  connected: 'connected', configured: 'done', pending: 'waiting',
  disconnected: 'offline', missing: 'offline', unavailable: 'offline', stopped: 'offline',
}

/** The last test of a vault key against its provider. */
export const keyCheckStates: Record<'ok' | 'rejected' | 'unreachable', StatusState> = {
  ok: 'done', rejected: 'blocked', unreachable: 'offline',
}

/** A dev machine as last observed: true, false, or not known. */
export function machineState(available: boolean | null | undefined, checking = false): StatusState {
  return checking ? 'working' : available ? 'connected' : available === false ? 'offline' : 'waiting'
}

/** An add-on's readiness on a machine. */
export function packState(status: { state: string; attention: boolean }): StatusState {
  return status.state === 'passed' ? 'done' : status.attention ? 'warning' : 'waiting'
}

/** A test box. One that needs a look waits on the owner. */
export const boxStates: Record<'idle' | 'in_use' | 'needs_look' | 'offline' | 'paused', StatusState> = {
  idle: 'connected', in_use: 'working', offline: 'offline', needs_look: 'you', paused: 'waiting',
}

export function boxStatus(box: TestBox): StatusState {
  if (box.live === false) return 'warning'
  if (box.cleanup_status === 'queued' || box.cleanup_status === 'blocked') return 'waiting'
  return box.devops ? 'working' : boxStates[box.state]
}

/** A required or advisory check reported by GitHub. */
export const ciStates: Record<'success' | 'failure' | 'pending' | 'missing' | 'unknown' | 'ambiguous', StatusState> = {
  success: 'done', failure: 'failed', pending: 'waiting', missing: 'warning', unknown: 'warning', ambiguous: 'warning',
}

/** A subagent request inside a turn. */
export const helperStates: Record<'queued' | 'running' | 'complete' | 'failed' | 'held' | 'cancelled', StatusState> = {
  queued: 'waiting', running: 'working', complete: 'done', failed: 'failed', held: 'waiting', cancelled: 'stopped',
}

/** An estimate against what the run took. */
export const forecastStates: Record<'early' | 'within' | 'late', StatusState> = {
  early: 'done', within: 'done', late: 'warning',
}

/** The integration check on the dev target. */
export function integrationState(check: { status: string; current?: boolean; stale?: unknown }, active: boolean, pending: boolean): StatusState {
  if (active || (check.current && pending)) return 'working'
  if (check.status === 'failed') return 'failed'
  if (check.status === 'blocked') return 'blocked'
  if (check.stale) return 'warning'
  return check.status === 'cancelled' ? 'stopped' : check.current ? 'done' : 'waiting'
}

/** Production health over a window. */
export function healthState(availability: string): StatusState {
  return availability === 'down' ? 'failed' : availability === 'unknown' || availability === 'degraded' ? 'warning' : 'done'
}
