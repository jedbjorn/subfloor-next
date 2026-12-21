import type { Delivery, DeliveryRound, Project, RepairLimit, Run, Status, UnitLimit, WorkUnit } from './api'
import { featureLabel, reference } from './references.ts'
import { matches } from './search.ts'

type Assignment = Pick<Run, 'kind' | 'work_ref' | 'feature_ref'>

export function workLabel(item: Assignment) {
  if (item.kind === 'ask') return 'Ask'
  return reference(item.work_ref ?? {}, item.kind === 'build' ? 'Mini-sprint' : 'Sprint')
}

export function matchesWork(query: string, item: Assignment, ...parts: (string | undefined)[]) {
  const term = query.trim()
  if (!term) return true
  if (/^#\d+$/.test(term)) return item.work_ref?.number === Number(term.slice(1))
  return matches(term, workLabel(item), item.feature_ref ? featureLabel(item.feature_ref) : '', ...parts)
}

export function unitLabel(id: number, units?: WorkUnit[]) {
  return reference({ number: id, title: units?.find(u => u.id === id)?.title }, 'DEV unit')
}

export function changedDev(run: Run, project: Project) {
  return run.environment_revision !== project.environment_revision || run.machine_id !== project.machine_id
}

export function turnLimit(repairs: RepairLimit, planner: boolean, maxUnits: UnitLimit = 1) {
  // Only a planned sprint can split DEV. One REV judges the combined candidate.
  return (planner ? maxUnits + 3 : 2) + repairs * 2
}

export function activeUnit(delivery?: Delivery | null) {
  if (delivery?.stage === 'development')
    return delivery.units?.find(unit => unit.id === delivery.active_unit && unit.state === 'active')
}

export function canSteer(run: Run | NonNullable<Run['job_followup']>) {
  if (!run.input_open || run.status !== 'running' || run.cancel_requested) return false
  const delivery = 'delivery' in run && run.delivery
  if (!delivery || delivery.stage === 'repair') return true
  if (delivery.stage !== 'development') return false
  if (delivery.active_unit != null || delivery.units?.length) return activeUnit(delivery)?.kind === 'build'
  return true
}

export function prerequisites(unit: WorkUnit, units: WorkUnit[] | undefined) {
  return unit.requires.length ? 'After ' + unit.requires.map(id =>
    reference({ number: id, title: units?.find(u => u.id === id)?.title })).join(', ') : 'No prerequisites'
}

export function unitState(unit: WorkUnit, running: boolean) {
  if (!running && unit.state === 'pending') return 'Skipped'
  if (!running && unit.state === 'active') return 'Stopped'
  return { done: 'Done', active: 'Active', pending: 'Pending', stopped: 'Stopped' }[unit.state]
}

export function timeLimit(seconds: number) {
  return seconds % 60 === 0 ? seconds / 60 + ' min' : seconds + ' sec'
}

export function liveRound(delivery: Delivery) {
  return delivery.stage === 'repair' ? delivery.rounds.length + 1 : 1
}

type Result = Pick<Run, 'status' | 'kind' | 'delivery'>

function approved(delivery: Delivery) {
  const latest = delivery.rounds.at(-1)
  return latest?.check === 'passed' && latest.verdict === 'approved' && latest.reviewer &&
    latest.tree && latest.base && latest.evidence?.trim() && !latest.gaps?.trim() &&
    (!delivery.live_drive || latest.drive?.passed)
}

// Concluded reports remain available as historical evidence after target changes.
export function concluded({ status, kind, delivery }: Result) {
  return !!(kind === 'sprint' && status === 'verified' && delivery?.stage === 'concluded' &&
    delivery.plan?.feasible && delivery.conclusion?.spec_id && delivery.conclusion.doc_id && approved(delivery))
}

// Terminal run state takes precedence over a previously recorded review stage.
// A repair can be interrupted with a perfectly valid check on the earlier tree.
export function outcome(run: Result, outdated = false): { status: Status; label?: string } {
  const { status, kind, delivery } = run
  if (outdated && status === 'verified') return { status: 'complete', label: 'Past result' }
  if (!delivery) return { status, label: status === 'verified' && kind !== 'ask' ? 'Check passed' : undefined }

  const latest = delivery.rounds.at(-1)
  switch (status) {
    case 'running':
      if (delivery.stage === 'development' && delivery.units?.length) {
        const unit = activeUnit(delivery)
        return { status, label: unit ? unitLabel(unit.id, delivery.units) + (unit.kind === 'report' ? ' · Read-only report' : '') : 'DEV handoff' }
      }
      return { status, label: {
        planning: 'PLN planning', development: 'DEV working', checking: 'Checking candidate',
        driving: 'Live drive', review: 'REV reviewing', repair: 'DEV repair ' + delivery.rounds.length,
        concluding: 'PLN concluding', approved: 'Finishing', changes_requested: 'Finishing',
        failed: 'Finishing', stalled: 'Finishing', blocked: 'Finishing', concluded: 'Finishing',
      }[delivery.stage] }
    case 'blocked':
      if (delivery.stage === 'stalled' && latest?.verdict === 'stalled') return { status, label: 'REV stalled' }
      if (delivery.plan?.feasible === false) return { status, label: 'PLN found a blocker' }
      if (delivery.stage === 'concluding') return { status, label: 'Conclusion blocked' }
      return { status, label: delivery.stage === 'changes_requested' ? 'Changes requested' : 'Blocked' }
    case 'failed':
      if (delivery.stage === 'failed' && latest?.verdict === 'failed') return { status, label: 'REV rejected' }
      return { status, label: latest?.check === 'failed' ? 'Check failed' : 'Failed' }
    case 'verified':
    case 'complete':
      if (concluded(run)) return { status, label: 'Sprint concluded' }
      if (status === 'verified' && !delivery.planner && delivery.stage === 'approved' && approved(delivery)) {
        const repair = delivery.bot_pr && latest?.tree !== delivery.bot_pr.tree
        return { status, label: repair ? 'Local repair approved' : 'Review approved' }
      }
      return { status: 'blocked', label: delivery.planner ? 'Conclusion incomplete' : 'Review incomplete' }
    default:
      return { status }
  }
}

export function checkLabel(check: DeliveryRound['check'], active: boolean) {
  if (check === 'pending') return active ? 'Check pending' : 'Check incomplete'
  return 'Check ' + check
}
