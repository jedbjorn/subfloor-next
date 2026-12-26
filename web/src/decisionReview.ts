import type { ItemRef } from './references.ts'

export interface ReviewLink { number: number; relation: string }
export interface ReviewItem extends ItemRef {
  status: 'active' | 'proposed'
  revision: string
  body: string
  later: boolean
  stream: string | null
  features: ItemRef[]
  replaces: (ItemRef & { body: string })[]
  review?: ReviewLink[]
}
export interface Suggestion {
  numbers: number[]
  kind: string
  source: 'local' | 'jev' | 'proposal'
}
export interface Review {
  items: ReviewItem[]
  suggestions: Suggestion[]
  jev: boolean
}

export function reviewLabel(kind: string) {
  switch (kind) {
    case 'same': return 'Possible duplicate'
    case 'refines': return 'Refinement'
    case 'exception': return 'Exception'
    case 'conflicts': return 'Possible conflict'
    case 'replaces': return 'Possible replacement'
    case 'later': return 'For later'
    case 'stale': return 'Check what changed'
    default: return 'Related decisions'
  }
}

// A proposal may have both a full replacement and a partial change. Compare both
// before deciding whether to keep it separate. The old numbers can go out of date.
export function targets(item: ReviewItem) {
  return [...new Set([...(item.review ?? []).map(r => r.number), ...item.replaces.map(r => r.number)])]
}

export function initialDraft(items: ReviewItem[], conflict: boolean) {
  if (conflict) return ''
  // Keep the original reasons and the proposed words intact for the editor.
  return [...new Set([...items].sort((a, b) => a.number - b.number).map(d => d.body.trim()))].join('\n\n')
}

export function filing(items: ReviewItem[]) {
  const streams = new Set(items.flatMap(item => item.stream ? [item.stream] : []))
  const features = new Map(items.flatMap(item => item.features.map(f => [f.id, f] as const)))
  return {
    stream: streams.size === 1 ? [...streams][0] : null,
    mixed: streams.size > 1,
    later: items.some(item => item.later),
    features: [...features.values()].sort((a, b) => a.number - b.number),
  }
}

export function selectionIssue(items: ReviewItem[]) {
  if (items.length > 24) return 'Choose up to 24 decisions at a time.'
  if (items.some(d => d.later !== items[0].later)) {
    return items.some(d => d.status === 'proposed')
      ? 'This proposal and its sources have different timing. Keep the proposal separate or change Later under Filing and reopen the review.'
      : 'Keep decisions for later separate from those in force now.'
  }
  return ''
}

export function groupKey(group: Suggestion) {
  return [...group.numbers].sort((a, b) => a - b).join(',')
}

// Either direction of a comparison can return a pair. Keep the more useful
// warning when it does, and always leave proposals with their own review.
export function combineSuggestions(suggestions: Suggestion[]) {
  const groups = new Map<string, Suggestion>()
  for (const next of suggestions) {
    const key = groupKey(next)
    const prev = groups.get(key)
    if (!prev || next.source === 'proposal' ||
      (prev.source !== 'proposal' && prev.kind !== 'conflicts' && next.source === 'jev')) {
      groups.set(key, next)
    }
  }
  return [...groups.values()]
}

// A proposal alone can stand separately. When it also retires a decision,
// reusing just the proposal would silently discard the standing terms.
export function wordingIssue(items: ReviewItem[], conflict: boolean, text: string) {
  const clean = (s: string) => s.replace(/\s/gu, '').toLowerCase()
  const draft = clean(text)
  if (!draft) return ''
  const proposal = items.find(d => d.status === 'proposed')
  if (proposal && (conflict || items.length > 1) && draft === clean(proposal.body)) {
    return conflict ? 'Clarify which terms still apply.' : 'Include the terms that still apply or keep the proposal separate.'
  }
  if (conflict && items.length > 1 && items.every(d => draft.includes(clean(d.body)))) {
    return 'Resolve the conflicting terms before publishing.'
  }
  return ''
}
