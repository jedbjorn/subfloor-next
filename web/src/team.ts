// The project's team: Solo, Small team or Large team, and the seats each mode gives.
// A seat is a numbered lane of a role, such as DEV 2. ADM is one per project and not a seat.
import type { AgentHistory, AgentWork, Mode, Project, Role, Seat, SeatRole, Thread } from './api.ts'

export const teamSizes: Record<Mode, Record<SeatRole, number>> = {
  solo: { PLN: 1, DEV: 1, REV: 1 },
  small: { PLN: 1, DEV: 2, REV: 1 },
  large: { PLN: 2, DEV: 4, REV: 3 },
}
export const modeNames: Record<Mode, string> = { solo: 'Solo', small: 'Small team', large: 'Large team' }
/** The counts beside each choice, in a few words. */
export const modeSeats: Record<Mode, string> = {
  solo: '1 PLN · 1 DEV · 1 REV',
  small: '1 PLN · 2 DEV · 1 REV',
  large: '2 PLN · 4 DEV · 3 REV',
}

export function seatName(seat: Pick<Seat, 'role' | 'lane'>) {
  return seat.role + ' ' + seat.lane
}

/** A recorded number stays visible after shrinking to a single agent. */
export function seatLabel(_project: Pick<Project, 'seats'>, role: Role, lane?: number | null) {
  return lane ? role + ' ' + lane : role
}

export type Agent = { role: Role; lane?: number; state: Seat['state'] | 'former' | 'history' }
export function sameAgent(a: { role: Role; lane?: number | null }, b: { role: Role; lane?: number | null }) {
  return a.role === b.role && (a.lane ?? undefined) === (b.lane ?? undefined)
}

export function roster(role: Role, seats: Seat[], histories: AgentHistory[]): Agent[] {
  if (role === 'ADM') return [{ role, state: 'open' }]
  const rows: Agent[] = seats.filter(s => s.role === role)
  for (const history of histories) {
    if (history.role !== role || rows.some(s => sameAgent(s, history))) continue
    const lane = history.lane
    rows.push({ role, lane, state: lane ? 'former' : 'history' })
  }
  return rows.sort((a, b) => (a.lane ?? Infinity) - (b.lane ?? Infinity))
}

export function subagentCount(count: number) {
  return count === 1 ? '1 subagent running' : count + ' subagents running'
}

export const stepNames: Record<string, string> = {
  plan: 'Planning', develop: 'Development', unit: 'Development', check: 'Check',
  review: 'Review', repair: 'Repair', respec: 'Spec correction', verify: 'Verification',
  assess: 'Assessment', sync: 'Sync', conclude: 'Conclusion', liberties: 'Liberty check',
}

type AgentState = {
  project_id: string | null
  projects: Pick<Project, 'id' | 'seats'>[]
  agent_work?: AgentWork[]
  conversations?: Pick<Thread, 'id' | 'role' | 'lane' | 'title' | 'status' | 'paused' | 'question' | 'set_aside' | 'live_question_id' | 'open_questions' | 'activity'>[]
}

/** What glows behind an agent's icon. Working, busy and draining move; queued and paused hold still. */
export type Ripple = 'working' | 'busy' | 'queued' | 'paused' | 'draining'
/** The one sign at the right of an agent's card. */
export type AgentMark = 'question' | 'blocked' | 'failed' | 'result'

/** Capacity is shared. Only the person's own assignments carry details.
 * Current and the order of the private transcript index play no part.
 * `issues`: the project's recent failures, as the project list counts them. */
export function agentState(data: AgentState, role: Role, lane?: number, issues: { role?: Role; lane?: number; detail: string }[] = []) {
  const agent = { role, lane }
  const seat = data.projects.find(p => p.id === data.project_id)?.seats?.find(s => sameAgent(s, agent))
  const { work, next, request, result, pause, results = 0, queued = 0, paused = 0 } = data.agent_work?.find(a => sameAgent(a, agent)) ?? {}
  const busy = !!work || !!seat?.busy
  const open = role === 'ADM' || seat?.state === 'open'
  const available = !!open && !busy
  const label = [
    seat?.state === 'draining' ? 'Draining' : !open ? lane ? 'Former' : 'Unnumbered' : '',
    busy ? work ? 'Working' : 'Busy' : available && !queued && !paused ? 'Available' : '',
    queued ? queued + ' queued' : '',
    paused ? paused === 1 ? 'Paused' : paused + ' paused' : '',
  ].filter(Boolean).join(' · ')
  const task = work ?? next ?? pause
  const detail = [work?.subagents && subagentCount(work.subagents), task?.stage && (stepNames[task.stage] ?? task.stage), task?.title].filter(Boolean).join(' · ')
  // Capacity can be occupied by someone else. It never gives this
  // person a busy mark, nor does the agent's place in a future stage.
  const signal = request ? 'needs' as const : results ? 'result' as const :
    paused ? 'paused' as const : work ? 'running' as const : undefined
  const stripe = signal === 'running' && (work?.kind === 'sprint' || work?.kind === 'mini')
  // The glow keeps the same order: a pause before work. A draining seat is finishing
  // its work, so it says that first. Working comes before a turn that waits.
  const ripple: Ripple | undefined = paused ? 'paused' : seat?.state === 'draining' ? 'draining'
    : work ? 'working' : busy ? 'busy' : queued ? 'queued' : undefined
  // A chat whose latest turn is blocked says so until that chat goes on, read or closed.
  // A pause, a question, what the person set aside and work under way are not a block.
  // A failure shows while it is recent, as in the project list and Check in.
  const own = (data.conversations ?? []).filter(t => sameAgent(t, agent))
  const blocked = own.find(t => t.status === 'blocked' && !t.paused && !t.question && !t.set_aside && !t.live_question_id &&
    !t.open_questions && !t.activity?.some(a => a.state !== 'result'))
  const failed = !blocked && issues.some(i => i.detail === 'failed' && !!i.role && sameAgent(i as { role: Role; lane?: number }, agent))
  // A request that waits on a block outside, as a merge GitHub holds back, is a block and not a question.
  const mark: AgentMark | undefined = request ? request.kind === 'merge_blocked' ? 'blocked' : 'question' : blocked ? 'blocked' : failed ? 'failed' : results ? 'result' : undefined
  const stop = blocked ?? (failed ? own.find(t => t.status === 'failed') : undefined)
  return { available, busy, queued, paused, work, next, request, result, results, pause, label, detail, signal, stripe,
    ripple, mark, stop, draining: seat?.state === 'draining' }
}

function list(names: string[]) {
  return names.length < 2 ? names.join('') : names.slice(0, -1).join(', ') + ' and ' + names.at(-1)
}

/** What a switch to `mode` drains: seats with work finish it first, idle ones close at once. */
export function drainNotice(project: Pick<Project, 'seats'>, mode: Mode) {
  const leaving = (project.seats ?? []).filter(s => s.lane > teamSizes[mode][s.role])
  const busy = leaving.filter(s => s.busy).map(seatName)
  const idle = leaving.filter(s => !s.busy).map(seatName)
  const parts = []
  if (busy.length) parts.push(list(busy) + (busy.length > 1 ? ' finish their work, then close.' : ' finishes its work, then closes.'))
  if (idle.length) parts.push('Closes ' + list(idle) + '.')
  if (parts.length) parts.push('Chats stay.')
  return parts.join(' ')
}
