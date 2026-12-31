// What the launch form knows without the app's state: the kinds of work,
// the on/off options and what a role's proposal carries. The host checked
// every proposal first (src/launch.rs); this file only lays it out.

import type { Status as RunState } from './api'
import type { Lead } from './models.svelte'

/** Something that can start. A quick fix and a mini-sprint are Builds. A mini-sprint has no form: a role starts it on the person's word in the chat. */
export type LaunchKind = 'quick-fix' | 'mini-sprint' | 'sprint'
export type Seat = 'PLN' | 'DEV' | 'REV'
type Preset = 'quick' | 'medium' | 'big'

export const launchKinds: Record<LaunchKind, { label: string; start: string; run: 'build' | 'sprint'; preset: Preset }> = {
  'quick-fix': { label: 'Quick fix', start: 'Start quick fix', run: 'build', preset: 'quick' },
  'mini-sprint': { label: 'Mini-sprint', start: 'Start mini-sprint', run: 'build', preset: 'medium' },
  sprint: { label: 'Sprint', start: 'Start sprint', run: 'sprint', preset: 'big' },
}

/** What the form can start. */
export function formKinds(team: boolean): LaunchKind[] {
  return team ? ['quick-fix', 'sprint'] : ['quick-fix']
}

/** What the host saved for a role's proposal, plus what became of it. */
export interface LaunchProposal {
  kind: LaunchKind
  request: string
  spec?: number
  criteria?: string
  feature?: { id: string; number: number; title: string }
  presets?: Partial<Record<Seat, Preset>>
  /** Models the person named for a seat. */
  models?: Partial<Record<Seat, Lead>>
  units?: number
  /** The sprint this one goes on from, and the finished units it keeps. */
  continues?: { id: string; number: number; units: string[]; stops: boolean }
  /** Plain switches the role set. */
  options?: Record<string, boolean>
  /** Switches only the person can grant, each with the person's own words. */
  grants?: Record<string, string>
  /** Grants the role proposed without the person's words: left off. */
  suggested?: string[]
  /** What the host dropped or corrected. */
  notes?: string[]
  /** The person's go that started it, in their own words. */
  said?: string
  launched?: {
    id: string; conversation_id: string; kind: 'build' | 'sprint'
    number?: number | null; label?: string | null; status?: RunState; stopping?: boolean
    seats?: (Lead & { role: Seat })[] | null
  }
  /** The person has looked at it. */
  seen?: boolean
  replaced?: boolean
}

/**
 * An on or off option of a launch. `field` is the launch request's own name
 * for it. A `grant` gives something only the person can give: a proposal
 * never turns it on without their words. The form draws some below
 * itself, because each depends on the project; any other row here, and any
 * switch a proposal carries that this file does not list, is drawn as a
 * plain checkbox and sent as `field: true`. To add a switch, add a row here
 * and one in `src/launch.rs`.
 */
export interface LaunchSwitch {
  key: string
  field: string
  label: string
  hint?: string
  kinds: LaunchKind[]
  grant?: boolean
  /** Folded under More options. */
  more?: boolean
  /** Only with independent review. */
  review?: boolean
  /** A line under the switch, by its state. */
  detail?: { off: string; on: string }
}

export const launchSwitches: LaunchSwitch[] = [
  { key: 'live_drive', field: 'live_drive', label: 'Live drive', kinds: ['mini-sprint', 'sprint'] },
  { key: 'merge', field: 'merge_approved', label: 'Merge when verified', kinds: ['mini-sprint', 'sprint'] },
  { key: 'repair', field: 'repairs', label: 'Automatic repair', kinds: ['mini-sprint', 'sprint'], more: true },
  { key: 'yolo', field: 'yolo', label: 'YOLO', kinds: ['mini-sprint', 'sprint'], grant: true, review: true,
    detail: {
      off: 'Deliver without stopping to ask. Runs with Full access.',
      on: 'Deliver without stopping to ask. Runs with Full access. Keeps going past review check-ins; sign-ins and round 8 still ask. Ends with the liberties taken.',
    } },
]

/** The switches the form draws with their own rules. */
const drawn = new Set(['live_drive', 'merge', 'repair'])

function words(key: string) {
  const text = key.replace(/[_-]+/g, ' ').trim()
  return text.charAt(0).toUpperCase() + text.slice(1)
}

export function switchFor(key: string): LaunchSwitch {
  return launchSwitches.find(s => s.key === key) ??
    { key, field: key, label: words(key), kinds: ['quick-fix', 'mini-sprint', 'sprint'], grant: true }
}

/**
 * The switches drawn as plain checkboxes for this kind: listed ones and those
 * a proposal carries. Pass `review` to leave out what needs a review this
 * launch does not have.
 */
export function otherSwitches(kind: LaunchKind, proposal?: LaunchProposal, review = true): LaunchSwitch[] {
  const carried = [...Object.keys(proposal?.options ?? {}), ...Object.keys(proposal?.grants ?? {}), ...(proposal?.suggested ?? [])]
  const keys = new Set([...launchSwitches.map(s => s.key), ...carried])
  // Older proposals can carry the retired wake option. Never draw or send it.
  return [...keys].filter(key => !drawn.has(key) && key !== 'wake' && key !== 'wake_on_jobs').map(switchFor)
    .filter(s => s.kinds.includes(kind) && (review || !s.review))
}

/** How a proposal sets a switch: on with the person's words, on or off by the role, or untouched. */
export function proposed(proposal: LaunchProposal | undefined, key: string): boolean | undefined {
  if (!proposal) return
  if (proposal.grants && Object.hasOwn(proposal.grants, key)) return true
  // A grant the role only suggested stays off until the person turns it on.
  if (proposal.suggested?.includes(key)) return false
  if (proposal.options && Object.hasOwn(proposal.options, key) && !switchFor(key).grant) return proposal.options[key]
}

/** The request fields for the other switches that are on. */
export function switchFields(kind: LaunchKind, values: Record<string, boolean>, proposal?: LaunchProposal, review = true) {
  return Object.fromEntries(otherSwitches(kind, proposal, review).filter(s => values[s.key]).map(s => [s.field, true]))
}

export interface Summary {
  kind: LaunchKind
  review: boolean
  plan: boolean
  units: number
  drive: boolean
  /** Runs as the next turn of the open DEV chat. */
  here: boolean
}

/** One line on what starting does. */
export function summary({ kind, review, plan, units, drive, here }: Summary) {
  const where = here ? 'in this chat' : 'in a new DEV chat'
  const build = kind === 'sprint' && plan && units > 1 ? `DEV builds up to ${units} units` : kind === 'quick-fix' ? 'DEV builds it' : 'DEV builds'
  const steps = [plan && 'PLN plans', build,
    review && (drive ? 'REV reviews with Live drive' : 'REV reviews'), plan && 'PLN reports']
    .filter(Boolean) as string[]
  const line = steps.length > 1 ? steps.slice(0, -1).join(', ') + ' and ' + steps.at(-1) : steps[0]
  return line + ', ' + where + '.'
}

/** A grant that came with the proposal, in the person's own words. */
export function carried(proposal: LaunchProposal | undefined, values: Record<string, boolean>) {
  return Object.entries(proposal?.grants ?? {}).filter(([key]) => values[key])
    .map(([key, said]) => ({ key, label: switchFor(key).label, said }))
}

/** The compact card's line: what was proposed, cut to one line. */
export function cardLine(proposal: LaunchProposal) {
  const text = (proposal.request || proposal.feature?.title || '').split('\n')[0].trim()
  return text.length > 90 ? text.slice(0, 89).trimEnd() + '…' : text
}

/** The latest turn of a chat whose proposal still waits for the person. */
export function openProposal<T extends { launch?: LaunchProposal }>(runs: T[]): T | undefined {
  for (let i = runs.length - 1; i >= 0; i--) {
    const { launch } = runs[i]
    if (launch) return launch.launched || launch.replaced ? undefined : runs[i]
  }
}
