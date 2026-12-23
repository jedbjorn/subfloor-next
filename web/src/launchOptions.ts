// What the launch form knows without the app's state: the kinds of work,
// the on/off options and what a role's proposal carries. The host checked
// every proposal first (src/launch.rs); this file only lays it out.

/** Something a person can start. A quick fix and a mini-sprint are Builds. */
export type LaunchKind = 'quick-fix' | 'mini-sprint' | 'sprint'
export type Seat = 'PLN' | 'DEV' | 'REV'
type Preset = 'quick' | 'medium' | 'big'

export const launchKinds: Record<LaunchKind, { label: string; start: string; run: 'build' | 'sprint'; preset: Preset }> = {
  'quick-fix': { label: 'Quick fix', start: 'Start quick fix', run: 'build', preset: 'quick' },
  'mini-sprint': { label: 'Mini-sprint', start: 'Start mini-sprint', run: 'build', preset: 'medium' },
  sprint: { label: 'Sprint', start: 'Start sprint', run: 'sprint', preset: 'big' },
}

/** What a role's chat can start: new work is planned first. `kinds` in src/launch.rs has the same. */
export function kindsFor(role: 'DEV' | 'PLN' | 'REV' | 'ADM', team: boolean): LaunchKind[] {
  if (role === 'PLN') return team ? ['mini-sprint', 'sprint'] : ['mini-sprint']
  return role === 'REV' ? [] : ['quick-fix']
}

/** What a person can start from a page of their own. */
export function allKinds(team: boolean): LaunchKind[] {
  return team ? ['quick-fix', 'mini-sprint', 'sprint'] : ['quick-fix', 'mini-sprint']
}

/** What the host saved for a role's proposal, plus what became of it. */
export interface LaunchProposal {
  kind: LaunchKind
  request: string
  criteria?: string
  feature?: { id: string; number: number; title: string }
  presets?: Partial<Record<Seat, Preset>>
  units?: number
  /** Plain switches the role set. */
  options?: Record<string, boolean>
  /** Switches only the person can grant, each with the person's own words. */
  grants?: Record<string, string>
  /** Grants the role proposed without the person's words: left off. */
  suggested?: string[]
  /** What the host dropped or corrected. */
  notes?: string[]
  launched?: { id: string; conversation_id: string; kind: 'build' | 'sprint' }
  replaced?: boolean
}

/**
 * An on or off option of a launch. `field` is the launch request's own name
 * for it. A `grant` gives something only the person can give: a proposal
 * never turns it on without their words. The form draws the four below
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
  { key: 'merge', field: 'merge_approved', label: 'Merge approved units',
    hint: 'each approved PR merges when its checks pass', kinds: ['sprint'], grant: true },
  { key: 'repair', field: 'repairs', label: 'Automatic repair', kinds: ['mini-sprint', 'sprint'], more: true },
  { key: 'wake', field: 'wake_on_jobs', label: 'Wake DEV when jobs finish', kinds: ['quick-fix', 'sprint'], more: true },
  { key: 'yolo', field: 'yolo', label: 'YOLO', kinds: ['mini-sprint', 'sprint'], grant: true, review: true,
    detail: {
      off: 'Deliver without stopping to ask. Runs with Full access.',
      on: 'Deliver without stopping to ask. Runs with Full access. Keeps going past review check-ins; sign-ins and round 8 still ask. Ends with the liberties taken.',
    } },
]

/** The switches the form draws with their own rules. */
const drawn = new Set(['live_drive', 'merge', 'repair', 'wake'])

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
  return [...keys].filter(key => !drawn.has(key)).map(switchFor)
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
  const steps = [kind === 'sprint' && plan && 'PLN plans', build,
    review && (drive ? 'REV reviews with Live drive' : 'REV reviews'),
    kind === 'sprint' ? plan && 'PLN reports' : kind === 'mini-sprint' && 'PLN concludes']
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
