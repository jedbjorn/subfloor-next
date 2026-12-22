import type { Project, RepairLimit, Role, UnitLimit } from './api'
import type { HelperChoice } from './mixed'
import type { Lead, Selection } from './models.svelte'

export type Slot = HelperChoice['workload']
export type Policy = {
  review: boolean; repairs: RepairLimit; live_drive: boolean; max_units: UnitLimit; helpers: Slot[]
}
export type DeliveryDefaults = Record<Slot, Policy> & { grant: string; sprint: Policy | null; review_rounds?: number }

/** DEV work units a planned sprint may offer. */
export const unitChoices = [2, 3, 4, 5, 6, 7, 8, 9, 10] as const
export type Launch = {
  user: string; project: string; grant: string; timeout_seconds: number
  expected: Policy | null; override?: boolean; from_run?: string
}
export const direct: Policy = { review: false, repairs: 0, live_drive: false, max_units: 1, helpers: [] }
export const quality: Policy = { ...direct, review: true, repairs: 1 }

/** Automatic repair is on (1) or off (0). Live drive always repairs. */
export function repairLimit(repairs: RepairLimit, drive: boolean): RepairLimit {
  return drive || repairs ? 1 : 0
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
