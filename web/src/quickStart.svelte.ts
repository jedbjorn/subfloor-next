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

/** What the message box lent to a card's dialog: its words, behind the card's `own`, and its files. */
export interface Lent { own: string; words: string; literal: boolean; files: number[] }

/** Closing gives the box its words back, also changed ones; a card keeps only what was typed in it. */
export function giveBack(text: string, { own, words }: Pick<Lent, 'own' | 'words'>): { box: string; card: string } {
  if (!words) return { box: '', card: text }
  const at = text.lastIndexOf(words)
  if (at >= 0) return { box: words, card: (text.slice(0, at).trimEnd() + '\n\n' + text.slice(at + words.length).trimStart()).trim() }
  return own && text.startsWith(own) ? { box: text.slice(own.length).trim(), card: own } : { box: text.trim(), card: '' }
}
