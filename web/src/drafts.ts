import type { Role, Run } from './api'
import { initialSelection } from './models.svelte'
import { excerpt, quoteHeading, sourceLine } from './roleHandoff'
import type { Feature } from './planning'
import { openingOf, setupPrompt, starterCard, type StarterKey } from './starters'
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

// Keep existing questions, unconfirmed turns and drafts in other roles intact.
export function setupDraft(prompt = setupPrompt) {
  if (ws.project?.role !== 'admin') return
  const key = draftKey('ADM')
  if (!hasDraft('ADM')) {
    ws.drafts[key] = { ...createAskDraft('ADM', prompt, ws.drafts[key]?.selection),
      starter: prompt === setupPrompt ? 'set-up-project' : undefined }
  }
  ws.newChat('ADM')
}

/** A new chat with a role on a task from starters.ts, ready to send. A draft there is kept. */
export function startDraft(role: Role, starter: StarterKey) {
  const card = starterCard(role, ws.project?.role === 'admin', starter)
  if (!card) return
  if (!hasDraft(role)) ws.drafts[draftKey(role)] = { ...createAskDraft(role, openingOf(card) ?? '', { workload: card.workload }), starter }
  ws.newChat(role)
}

// Take work to the role it belongs to. The draft holds what the earlier role
// worked out, quoted, and a link back. Nothing leaves that chat until the
// person sends it. A draft they already have there is kept.
export function handoffDraft(run: Run, offer: NonNullable<Run['handoff']>) {
  const feature = run.feature_id ?? undefined
  const key = draftKey(offer.to, undefined, feature)
  const source = sourceLine(run)
  const current = ws.drafts[key]
  if (!ws.pending[key] && !current?.busy && !current?.prompt?.includes(source)) {
    const text = [
      offer.what,
      ...(offer.notes ? [quoteHeading + ws.role + '. Check it before you rely on it.', excerpt('Notes', offer.notes, 8000).text] : []),
      source,
    ].join('\n\n')
    if (current?.prompt?.trim()) ws.drafts[key] = { ...current, prompt: current.prompt.trim() + '\n\n' + text, literal: true, snapshot: undefined }
    else {
      // ADM's flag sweep asks for a spec.
      const [starter, workload, kind] = offer.to === 'PLN' ? [ws.role === 'ADM' ? 'start-spec' : 'mini-sprint', 'medium', 'ask'] as const
        : offer.to === 'DEV' ? ['ui-fix', 'quick', 'build'] as const : [undefined, 'medium', 'ask'] as const
      ws.drafts[key] = { ...createAskDraft(offer.to, text, { workload }), kind, starter, choseLead: true }
    }
  }
  ws.newChat(offer.to, feature)
}

// A mini-sprint starts in the chat. The draft says go; the person sends it.
export function miniSprintDraft(feature: Feature) {
  const key = draftKey('PLN', undefined, feature.id)
  if (!ws.drafts[key]?.prompt && !ws.pending[key]) {
    ws.drafts[key] = { ...createAskDraft('PLN', `Start a mini-sprint for feature #${feature.number} as it is written. Go.`, { workload: 'medium' }), starter: 'mini-sprint' }
  }
  ws.newChat('PLN', feature.id)
}

// Rewriting a spec starts from a cancelled sprint. Carry the reviewer's
// outstanding objections into a PLN chat on the feature, ready to send.
export function rewriteDraft(feature: string, round: number, objections: string, sprint?: number | null) {
  const key = draftKey('PLN', undefined, feature)
  if (!ws.drafts[key]?.prompt) {
    const prompt = `Rewrite the spec for this feature. Its sprint was cancelled after ${round} review rounds without approval.` +
      (objections ? `\n\nREV's outstanding objections: ${objections}` : '') +
      '\n\nA new sprint starts on the rewritten spec' + (sprint ? ` and goes on from Sprint #${sprint}, with its finished units.` : '.')
    ws.drafts[key] = createAskDraft('PLN', prompt, ws.drafts[key]?.selection)
  }
  ws.newChat('PLN', feature)
}
