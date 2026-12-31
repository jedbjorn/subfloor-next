import type { Delivery, DeliveryRound, Project, RepairLimit, Run, Status, UnitLimit, WorkUnit } from './api'
import { featureLabel, reference } from './references.ts'
import { matches } from './search.ts'
import type { Lead } from './models.svelte'
import type { Step } from './timing'

type Assignment = Pick<Run, 'kind' | 'work_ref' | 'feature_ref'>

export function workLabel(item: Assignment) {
  if (item.kind === 'ask') return 'Ask'
  const ref = item.work_ref
  // A unit with a run of its own shares its sprint's number.
  if (ref?.unit) return reference({ number: ref.number, title: 'Unit ' + ref.unit + ' · ' + (ref.title ?? '') }, 'Sprint')
  return reference(ref ?? {}, ref?.label ?? (item.kind === 'build' ? 'Quick fix' : 'Sprint'))
}

export function matchesWork(query: string, item: Assignment, ...parts: (string | undefined)[]) {
  const term = query.trim()
  if (!term) return true
  if (/^#\d+$/.test(term)) return item.work_ref?.number === Number(term.slice(1))
  // Quick fixes were called mini-sprints once: a name written down then still finds its work.
  const before = item.work_ref?.label === 'Quick fix' && term.includes('#') ? reference(item.work_ref, 'Mini-sprint') : ''
  return matches(term, workLabel(item), before, item.feature_ref ? featureLabel(item.feature_ref) : '', ...parts)
}

export function unitLabel(id: number, units?: WorkUnit[]) {
  return reference({ number: id, title: units?.find(u => u.id === id)?.title }, 'DEV unit')
}

export function changedDev(run: Run, project: Project) {
  return run.environment_revision !== project.environment_revision || run.machine_id !== project.machine_id
}

/** Review rounds in a typical reviewed run: at least 3, most often 4. */
export const typicalRounds = 4

/** Whether PLN plans and concludes, or only concludes what was agreed before. */
type Planner = boolean | 'concludes'

export function plannerOf(delivery: Pick<Delivery, 'planner' | 'agreed'>): Planner {
  return delivery.agreed ? 'concludes' : !!delivery.planner
}

/** Model turns with no repair, or in a typical run with automatic repair. */
export function turnCount(repairs: RepairLimit, planner: Planner, maxUnits: UnitLimit = 1) {
  // Only a planned sprint can split DEV. One REV judges the combined candidate.
  const once = planner === 'concludes' ? 3 : planner ? maxUnits + 3 : 2
  return repairs ? once + (typicalRounds - 1) * 2 : once
}

/** Repairs have no fixed count, so never print a maximum for them. */
export function turnText(repairs: RepairLimit, planner: Planner, maxUnits: UnitLimit = 1) {
  const n = turnCount(repairs, planner, maxUnits)
  return repairs ? `About ${n} model turns for a typical ${typicalRounds} review rounds` : `Up to ${n} model turns`
}

export const directTurnText = '1 model turn, plus a job follow-up if needed'

export function repairText(repairs: RepairLimit | undefined, rounds = 5) {
  return repairs === 0 ? 'No automatic repair' : `Automatic repair · asks you after ${rounds} rounds`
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

export function liveRound(delivery: Delivery) {
  return delivery.stage === 'repair' ? delivery.rounds.length + 1 : 1
}

type Result = Pick<Run, 'status' | 'kind' | 'delivery'>

/** The check passed, or REV judged that its failure is not from this change. */
export function checkSound(round: Pick<DeliveryRound, 'check' | 'unrelated'>) {
  return round.check === 'passed' || (round.check === 'failed' && !!round.unrelated)
}

function approved(delivery: Delivery) {
  // Units side by side were each approved in a run of their own.
  if (delivery.parallel) return !!delivery.merged
  const latest = delivery.rounds.at(-1)
  return latest && checkSound(latest) && latest.verdict === 'approved' && latest.reviewer &&
    latest.tree && latest.base && latest.evidence?.trim() && !latest.gaps?.trim() &&
    (!delivery.live_drive || latest.drive?.passed)
}

// Concluded reports remain available as historical evidence after target changes.
export function concluded({ status, kind, delivery }: Result) {
  if (status !== 'verified' || delivery?.stage !== 'concluded' || !delivery.conclusion || !approved(delivery)) return false
  if (delivery.agreed) return kind === 'build'
  return !!(kind === 'sprint' && delivery.plan?.feasible && delivery.conclusion.spec_id && delivery.conclusion.doc_id)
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
        return { status, label: unit ? unitLabel(unit.id, delivery.units) + (unit.kind === 'report' ? ' · Read-only report' : '') :
          delivery.parallel ? 'Units in progress' : 'DEV handoff' }
      }
      return { status, label: {
        planning: 'PLN planning', development: 'DEV working', checking: 'Checking · round ' + delivery.rounds.length,
        driving: 'Live drive', review: 'REV reviewing · round ' + delivery.rounds.length, repair: 'DEV repair ' + delivery.rounds.length,
        concluding: 'PLN concluding', approved: 'Finishing', changes_requested: 'Finishing',
        failed: 'Finishing', stalled: 'Finishing', blocked: 'Finishing', concluded: 'Finishing',
        escalated: 'Finishing', resuming: 'Continuing', correcting: 'PLN correcting the spec', limited: 'Paused · usage limit',
        continuing: 'Continuing on another model', liberties: 'Checking liberties',
        verifying: 'Verifying', merging: 'Merging',
      }[delivery.stage] }
    case 'queued':
      if (delivery.stage === 'continuing') return { status, label: delivery.paused?.choice === 'reset'
        ? 'Continuing after the reset' : 'Continuing on another model' }
      return { status }
    case 'blocked':
      if (delivery.stage === 'escalated') return { status, label: 'Waiting for you' +
        (delivery.escalations?.at(-1)?.step ? '' : ' · round ' + delivery.rounds.length) }
      if (delivery.stage === 'limited') return { status, label: 'Paused · usage limit' }
      if (delivery.stage === 'stalled' && latest?.verdict === 'stalled') return { status, label: 'REV stalled' }
      if (delivery.plan?.feasible === false) return { status, label: 'PLN found a blocker' }
      if (delivery.stage === 'concluding') return { status, label: 'Conclusion blocked' }
      if (delivery.stage === 'changes_requested')
        return { status, label: latest?.verified?.criteria.some(c => c.result === 'failed') ? 'Verification failed' : 'Changes requested' }
      return { status, label: 'Blocked' }
    case 'failed':
      if (delivery.stage === 'failed' && latest?.verdict === 'failed') return { status, label: 'REV rejected' }
      return { status, label: latest?.check === 'failed' ? 'Check failed' : 'Failed' }
    case 'verified':
    case 'complete':
      if (concluded(run)) return { status, label: kind === 'build' ? 'Mini-sprint concluded' : 'Sprint concluded' }
      if (status === 'verified' && !delivery.planner && delivery.stage === 'approved' && approved(delivery)) {
        const repair = delivery.bot_pr && latest?.tree !== delivery.bot_pr.tree
        return { status, label: repair ? 'Local repair approved' : 'Review approved' }
      }
      return { status: 'blocked', label: delivery.planner ? 'Conclusion incomplete' : 'Review incomplete' }
    default:
      return { status }
  }
}

/** What a round is, after its number. */
export function roundName(rounds: DeliveryRound[], index: number, units = false) {
  const { sync } = rounds[index]
  if (sync?.resolved) return 'Conflicts resolved'
  const place = sync?.sprint ? 'the sprint branch' : 'the default branch'
  if (sync?.conflicts?.length) return 'Conflicts with ' + place
  if (sync) return 'Synced with ' + place
  const repairs = rounds.slice(0, index).filter(r => !r.sync).length
  return repairs ? 'Repair ' + repairs : units ? 'Combined candidate' : 'Original'
}

export function checkLabel(check: DeliveryRound['check'], active: boolean) {
  if (check === 'pending') return active ? 'Check pending' : 'Check incomplete'
  return 'Check ' + check
}

/** Why a step did not run on the preset's first choice, in two or three words. */
export function routeWhy(reason?: string | null) {
  if (!reason) return ''
  if (reason === 'fallback after limit' || reason === 'switched by you' || reason === 'switched by planner') return reason
  if (reason.includes('Using your fallback')) return 'fallback at the reserve'
  if (!reason.includes(', the next ')) return ''
  return reason.includes('usage or more') ? 'fallback at the reserve' : 'fallback'
}

/** The model that ran a timeline step, and why when it was not the preset's first. */
export function stepLead(step: Pick<Step, 'stage' | 'round' | 'unit'>, d?: Delivery | null): { lead: Lead; why: string } | undefined {
  if (!d) return
  const pick = (lead?: Lead | null, reason?: string | null) => lead ? { lead, why: routeWhy(reason) } : undefined
  const round = d.rounds[step.round - 1]
  switch (step.stage) {
    case 'planning': return pick(d.plan?.planner, d.plan?.route_reason)
    case 'concluding': return pick(d.conclusion?.planner, d.conclusion?.route_reason)
    case 'review': return pick(round?.reviewer, round?.route_reason)
    case 'verifying': return pick(round?.verified?.lead, round?.verified?.route_reason)
    case 'repair': return round?.developer ? pick(round.developer, round.dev_route_reason) : pick(d.repairer, d.repair_route_reason)
    case 'development': {
      const unit = step.unit ? d.units?.find(u => u.id === step.unit) : undefined
      return unit ? pick(unit.developer, unit.route_reason) : pick(round?.developer, round?.dev_route_reason)
    }
  }
}

/** Board text only. Work labels are cut to length by the host, sometimes
 * in the middle of a destination. Keep the whole label and surrounding
 * words, including ordinary brackets. Never render a link within a button. */
export function boardTitle(text: string) {
  let out = ''
  const brackets: number[] = []
  for (let i = 0; i < text.length; i++) {
    const char = text[i]
    if (char === '\\' && i + 1 < text.length) {
      out += char + text[++i]
      continue
    }
    if (char === '[') brackets.push(out.length)
    if (char === ']' && brackets.length) {
      const open = brackets.pop()!
      if (text[i + 1] === '(') {
        out = out.slice(0, open) + out.slice(open + 1)
        // Balanced parentheses are valid in destinations. A missing close
        // means we only have a prefix of the saved destination.
        let depth = 1
        let close = ''
        for (i += 2; i < text.length; i++) {
          if (text[i] === '\\') i++
          else if (close) {
            if (text[i] === close) close = ''
          } else if (text[i] === '<') close = '>'
          else if ((text[i] === '"' || text[i] === "'") && /\s/.test(text[i - 1])) close = text[i]
          else if (text[i] === '(') depth++
          else if (text[i] === ')' && !--depth) break
        }
        continue
      }
    }
    out += char
  }
  return out
}

/** The same filtered rows supply both the cards and each column count.
 * Live work takes precedence over any older filing of this assignment. */
export function boardColumn(status: Status, board: Run['board'], waitsForYou: boolean) {
  if (status === 'queued') return 'Queued'
  if (status === 'running') return waitsForYou ? 'Needs attention' : 'Running'
  if (board?.request) return board.request === 'working' ? 'Running' : 'Needs attention'
  if (status === 'blocked' || status === 'failed') return board?.history ? 'Finished' : 'Needs attention'
  return 'Finished'
}
