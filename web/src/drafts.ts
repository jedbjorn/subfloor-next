import type { Role } from './api'
import { initialSelection } from './models.svelte'
import { draftScope, workspace as ws } from './workspace.svelte'

export function draftKey(role: Role, thread?: string, context?: string) {
  return draftScope(ws.data!) + (thread ?? (role + '/' + (context ?? '')))
}

export function hasDraft(role: Role) {
  const key = draftKey(role)
  const draft = ws.drafts[key]
  return !!(draft?.prompt || draft?.busy || draft?.wake || draft?.kind === 'build' || draft?.review || draft?.helpers || ws.pending[key])
}

export function createAskDraft(role: Role, prompt: string, selection = initialSelection(role)) {
  return { kind: 'ask' as const, prompt, selection, wake: false, literal: true }
}

// Keep text out of browser history and leave existing drafts and retries intact.
export function askDraft(role: Role, prompt: string) {
  const key = draftKey(role)
  if (!hasDraft(role)) {
    ws.drafts[key] = createAskDraft(role, prompt, ws.drafts[key]?.selection)
  }
  ws.newChat(role)
}

export const setupPrompt = 'Set up dev for this project. Find and run the usual checks on the active target and save them if they pass.'

// Keep existing questions, unconfirmed turns and drafts in other roles intact.
export function setupDraft(prompt = setupPrompt) {
  if (ws.project?.role !== 'admin') return
  const key = draftKey('ADM')
  if (!hasDraft('ADM')) {
    ws.drafts[key] = { ...createAskDraft('ADM', prompt, ws.drafts[key]?.selection), setup: true }
  }
  ws.newChat('ADM')
}

// Rewriting a spec starts from a cancelled sprint. Carry the reviewer's
// outstanding objections into a PLN chat on the feature, ready to send.
export function rewriteDraft(feature: string, round: number, objections: string) {
  const key = draftKey('PLN', undefined, feature)
  if (!ws.drafts[key]?.prompt) {
    const prompt = `Rewrite the spec for this feature. Its sprint was cancelled after ${round} review rounds without approval.` +
      (objections ? `\n\nREV's outstanding objections: ${objections}` : '') +
      '\n\nA new sprint starts on the rewritten spec.'
    ws.drafts[key] = createAskDraft('PLN', prompt, ws.drafts[key]?.selection)
  }
  ws.newChat('PLN', feature)
}
