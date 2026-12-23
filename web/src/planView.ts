import { workspace as ws } from './workspace.svelte'
import type { FeatureStatus, Flag, Stream } from './planning'

export const stages: Record<FeatureStatus, string> = {
  brainstorm: 'Brainstorm', long_term: 'Long term', near_term: 'Near term',
  next: 'Next', in_progress: 'In progress', shipped: 'Shipped', retired: 'Retired',
}
export const statuses = Object.keys(stages) as FeatureStatus[]

export function childStreams(id: string) {
  return ws.plan.streams.filter(s => s.parent_id === id)
}

export function destinations() {
  const parents = new Set(ws.plan.streams.map(s => s.parent_id))
  return ws.plan.streams.filter(s => !parents.has(s.id))
}

export function streamTree(parent: string | null = null, level = 0): Array<{ stream: Stream; level: number }> {
  return ws.plan.streams.filter(s => s.parent_id === parent).flatMap(stream =>
    [{ stream, level }, ...streamTree(stream.id, level + 1)])
}

export function scopeIds(id?: string): Set<string | null> | null {
  return !id ? null : id === 'unassigned'
    ? new Set([null])
    : new Set([id, ...streamTree(id).map(entry => entry.stream.id)])
}

export function featureFor(id: string | null) {
  return ws.plan.features.find(f => f.id === id)
}

/** The stream a flag counts for: its feature's, or its own. */
export function flagStream(flag: Flag) {
  return featureFor(flag.feature_id)?.stream_id ?? flag.stream_id
}

export function openFeature(feature: string) {
  ws.navigate({ tab: 'Roadmap', feature, flag: undefined, doc: undefined })
}

export function openDoc(doc: string) {
  const feature = featureFor(ws.plan.docs.find(d => d.id === doc)?.feature_id ?? null)
  const scope = scopeIds(ws.route.stream)
  const stream = !scope || scope.has(feature?.stream_id ?? null) ? ws.route.stream : undefined
  ws.navigate({ tab: 'Docs', doc, feature: undefined, flag: undefined, stream })
}
