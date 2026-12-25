import type { Project, RepairLimit, Role, Source, UnitLimit } from './api'
import type { HelperChoice } from './mixed'
import type { Lead, Selection } from './models.svelte'

export type Slot = HelperChoice['workload']
export type Policy = {
  review: boolean; repairs: RepairLimit; live_drive: boolean; max_units: UnitLimit; helpers: Slot[]
}
export type Part = Slot | 'sprint' | 'review_rounds'
/** What applies, and where each part comes from. */
export type DeliveryPolicies = Record<Slot, Policy> & {
  sprint: Policy | null; review_rounds: number; sources: Record<Part, Source>
}
export type DeliveryDefaults = DeliveryPolicies & { grant: string }

/** DEV work units a planned sprint may offer. */
export const unitChoices = [2, 3, 4, 5, 6, 7, 8, 9, 10] as const
export type Launch = {
  user: string; project: string; grant: string
  expected: Policy | null; override?: boolean; from_run?: string
}
export const direct: Policy = { review: false, repairs: 0, live_drive: false, max_units: 1, helpers: [] }
export const quality: Policy = { ...direct, review: true, repairs: 1 }
/** What applies while nothing is set. */
export const suggested: DeliveryPolicies = {
  quick: direct, medium: direct, big: direct, sprint: null, review_rounds: 5,
  sources: { quick: 'suggested', medium: 'suggested', big: 'suggested', sprint: 'suggested', review_rounds: 'suggested' },
}

export function needsSetup(project: Project, drive: boolean) {
  return !project.verify.trim() || (drive && !project.live_drive?.trim())
}

// A command creates a new DEV conversation. Only a deliberate model pin
// for a participating role carries over. Never send a continuation ID.
export function sprintPin(role: Role, choice: Selection, source: Lead): Partial<Record<Role, Selection>> {
  if (role === 'ADM' || (!choice.previous?.override && !choice.provider && !choice.model && !choice.effort)) return {}
  return { [role]: { workload: 'big', provider: source.provider, model: source.model || undefined, effort: source.effort || undefined } }
}
