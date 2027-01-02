// The quick starts on the New chat screen: one card per task of a role. PLN and DEV cards open a small dialog, an
// audit, the flag sweep and a clean-up of decisions start with the click, and the other ADM cards fill the message box. The server gives each
// its procedure and says what stands in for the person's words when there are none (src/starters.rs, skills/).
import type { Role, StreamRef } from './api'
import type { QuickIconName } from './lib/ui/quickIcons'
import type { Workload } from './models.svelte'
import { activeDocument, type Plan } from './planning.ts'
import { streamLabel } from './references.ts'

export type StarterKey = QuickIconName
export interface StarterCard {
  key: StarterKey
  label: string
  line: string
  /** The preset that fits. */
  workload: Workload
  build?: true
  /** `ask`: a dialog with this question. `now`: the click starts it. `box`: fills the message box with `opening`. */
  opens: { ask: string } | 'now' | { opening: string }
  /** What the click sends. Without it, what the server says for the card. */
  sends?: string
  /** Only for a project admin. */
  admin?: true
  /** Needs a team. */
  team?: true
}

export const setupPrompt = 'Set up dev for this project. Find and run the usual checks on the active target and save them if they pass.'

const cards: Record<Role, StarterCard[]> = {
  PLN: [
    { key: 'start-spec', label: 'Start a spec', line: 'Agree on what to build.', workload: 'medium',
      opens: { ask: 'What should it do? Empty is fine: PLN asks.' } },
    { key: 'mini-sprint', label: 'Start a mini-sprint', line: 'Something small, built today.', workload: 'medium',
      opens: { ask: 'What is the small thing? Empty is fine: PLN asks.' } },
    { key: 'start-sprint', label: 'Start a sprint', line: 'Build a spec that is ready.', workload: 'medium', team: true,
      opens: { ask: 'Anything PLN should know first?' } },
  ],
  DEV: [
    { key: 'ui-fix', label: 'UI fix or bug', line: 'Show it. DEV fixes it.', workload: 'quick', build: true,
      opens: { ask: 'What is wrong? A screenshot says most of it.' } },
  ],
  REV: [
    { key: 'data-leak-audit', label: 'Data Leak Audit', line: 'Signed in and signed out.', workload: 'big', opens: 'now' },
    { key: 'ram-audit', label: 'RAM Audit', line: 'Memory that never comes back.', workload: 'big', opens: 'now' },
    { key: 'test-audit', label: 'Test Audit', line: 'Tests that repeat, drag or miss something.', workload: 'big', opens: 'now' },
  ],
  ADM: [
    { key: 'flag-sweep', label: 'Flag sweep', line: 'RAM and data flags, to PLN.', workload: 'medium', opens: 'now' },
    { key: 'add-machine', label: 'Add a machine', line: 'Get another one working.', workload: 'medium', admin: true,
      opens: { opening: 'Let’s add a machine to this project.' } },
    { key: 'set-up-project', label: 'Set up this project', line: 'Dev target, checks and add-ons.', workload: 'medium', admin: true,
      opens: { opening: setupPrompt } },
    { key: 'admin-work', label: 'Admin work', line: 'Anything else it needs.', workload: 'quick', admin: true,
      opens: { opening: 'Look over this project’s setup and tell me what needs attention.' } },
  ],
}

// Offered where it applies: a clean-up when the server names a list for it, the instruction files in InstructionFiles.svelte.
const elsewhere: Partial<Record<Role, StarterCard[]>> = {
  PLN: [{ key: 'decisions-maintenance', label: 'Decisions maintenance', line: 'Confirm what still holds.', workload: 'medium', opens: 'now' }],
  ADM: [{ key: 'read-instructions', label: 'Instruction files', line: 'Bring over what matters.', workload: 'medium', admin: true,
    opens: { opening: 'Go through this project’s own instruction files once and put what still holds where every shell finds it.' } }],
}

/** The person's fullest list of decisions, when it is long enough to clean up. No stream: those for the whole project. */
export interface CleanUp { stream: StreamRef | null; count: number }

/** The cards of a role. A clean-up, while one is offered, goes first with PLN. */
export function starterCards(role: Role, admin: boolean, team = true, cleanUp?: CleanUp | null) {
  const own = cards[role].filter(card => (admin || !card.admin) && (team || !card.team))
  if (role !== 'PLN' || !cleanUp) return own
  const [card] = elsewhere.PLN!
  return [{ ...card, label: 'Review ' + cleanUp.count + ' decisions for ' + (cleanUp.stream?.name ?? 'the whole project'),
    sends: '$' + card.key + ' ' + (cleanUp.stream ? streamLabel(cleanUp.stream) : 'the whole project') }, ...own]
}

/** The chosen card, while this person can still have it. */
export function starterCard(role: Role, admin: boolean, key?: string) {
  return [...starterCards(role, admin), ...elsewhere[role] ?? []].find(card => card.key === key && (admin || !card.admin))
}

/** The card a chat began with, for its icon and name. */
export function startedWith(key?: string | null) {
  return [...Object.values(cards), ...Object.values(elsewhere)].flat().find(card => card.key === key)
}

/** The box says `opening` when nothing is typed. */
export const openingOf = (card?: StarterCard) => typeof card?.opens === 'object' && 'opening' in card.opens ? card.opens.opening : undefined

/** An audit is a skill, started by its name (src/starters.rs). Words the person had typed go with it. */
export function withSkill(card: StarterCard, words: string) {
  const sends = card.sends ?? (card.opens === 'now' && words ? '$' + card.key : '')
  return [sends, words].filter(Boolean).join(' ')
}

const order = { next: 0, in_progress: 1, near_term: 2, long_term: 3 } as Record<string, number>
/** Features with an agreed spec and criteria that nothing holds up and nobody builds yet. */
export function readySpecs(plan: Plan, busy: (status: Plan['runs'][number]['status']) => boolean) {
  const shipped = new Set(plan.features.filter(f => f.status === 'shipped').map(f => f.id))
  const written = new Set(plan.docs.filter(d => d.kind === 'spec' && activeDocument(d)).map(d => d.feature_id))
  const building = new Set(plan.runs.filter(r => r.kind === 'sprint' && busy(r.status)).map(r => r.feature_id))
  return plan.features
    .filter(f => f.status in order && !f.delivered && written.has(f.id) &&
      (f.has_criteria ?? !!f.criteria?.trim()) && !building.has(f.id) && f.blockers.every(b => shipped.has(b)))
    .sort((a, b) => order[a.status] - order[b.status] || a.number - b.number)
}
