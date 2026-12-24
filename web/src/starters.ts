// The cards on the New chat screen: what each role can begin with. A card
// with an `opening` is a task the role takes from the first message: the
// server gives it the procedure and the records it needs (src/starters.rs,
// skills/). The others only set the mode and the preset. A card starts
// nothing by itself and every choice it makes stays changeable.
import type { Role } from './api'
import type { Workload } from './models.svelte'

export type StarterKey = 'mini-sprint' | 'quick-fix' | 'question' | 'explore-idea' | 'follow-up-spec' | 'big-feature'
  | 'investigate-problem' | 'add-machine' | 'set-up-project' | 'admin-work' | 'read-instructions'
export interface StarterCard {
  key: StarterKey
  label: string
  line: string
  /** The preset that fits. */
  workload: Workload
  build?: true
  /** Sent when the person writes nothing. */
  opening?: string
  /** Only for a project admin. */
  admin?: true
}

export const setupPrompt = 'Set up dev for this project. Find and run the usual checks on the active target and save them if they pass.'

const question: StarterCard = { key: 'question', label: 'Ask a question', line: 'An answer. No files change.', workload: 'question' }
const cards: Record<Role, StarterCard[]> = {
  DEV: [
    { key: 'quick-fix', label: 'Quick fix', line: 'A bug or a tweak, built now.', workload: 'quick', build: true },
    question,
  ],
  PLN: [
    { key: 'mini-sprint', label: 'Mini-sprint', line: 'Agree on a small spec, then build it.', workload: 'medium',
      opening: 'Let’s do a mini-sprint.' },
    { key: 'explore-idea', label: 'Explore an idea', line: 'Research it, weigh the options.', workload: 'medium',
      opening: 'Let’s explore an idea.' },
    { key: 'follow-up-spec', label: 'Follow-up spec', line: 'What comes after a delivery.', workload: 'medium',
      opening: 'Let’s plan a follow-up to something we delivered.' },
    { key: 'big-feature', label: 'Big feature', line: 'From a goal to a spec.', workload: 'big',
      opening: 'Let’s plan a big feature.' },
    question,
  ],
  REV: [
    { key: 'investigate-problem', label: 'Investigate a problem', line: 'The cause, and what to do.', workload: 'medium',
      opening: 'Something is wrong. Help me find the cause.' },
    question,
  ],
  ADM: [
    { key: 'add-machine', label: 'Add a machine', line: 'Get another one working.', workload: 'medium', admin: true,
      opening: 'Let’s add a machine to this project.' },
    { key: 'set-up-project', label: 'Set up this project', line: 'Dev target, checks and add-ons.', workload: 'medium', admin: true,
      opening: setupPrompt },
    { key: 'admin-work', label: 'Admin work', line: 'Anything else it needs.', workload: 'quick', admin: true,
      opening: 'Look over this project’s setup and tell me what needs attention.' },
    question,
  ],
}

// Offered where it applies (InstructionFiles.svelte), never on the New chat screen.
const elsewhere: StarterCard[] = [
  { key: 'read-instructions', label: 'Instruction files', line: 'Bring over what matters.', workload: 'medium', admin: true,
    opening: 'Go through this project’s own instruction files once and put what still holds where every shell finds it.' },
]

export function starterCards(role: Role, admin: boolean) {
  return cards[role].filter(card => admin || !card.admin)
}

/** The chosen card, while this person can still have it. */
export function starterCard(role: Role, admin: boolean, key?: string) {
  return [...starterCards(role, admin), ...role === 'ADM' && admin ? elsewhere : []].find(card => card.key === key)
}
