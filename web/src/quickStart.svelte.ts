import type { StarterKey } from './starters'
import { workspace as ws } from './workspace.svelte'
import { attachments } from './attach.svelte'

/** What was written in a quick start's dialog. Closing it keeps this for the next time. */
type QuickDraft = { text: string; pick?: string }
export const quickDrafts = $state<Record<string, QuickDraft>>({})

/** One draft per card, in the place its chat begins. */
export function quickDraft(box: string, key: StarterKey) {
  const at = box + '#' + key
  quickDrafts[at] ??= { text: '' }
  return { draft: quickDrafts[at], files: attachments(at, ws.project!.id), drop: () => { delete quickDrafts[at] } }
}
export const holdsQuickDraft = () => Object.values(quickDrafts).some(d => d.text.trim())
