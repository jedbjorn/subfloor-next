import type { ItemRef } from './references'
import type { CardWait, Status, Kind, WorkRefs, Decision } from './api'

export type FeatureStatus = 'brainstorm' | 'long_term' | 'near_term' | 'next' | 'in_progress' | 'shipped' | 'retired'
export interface Stream {
  id: string
  number: number
  name: string
  purpose: string
  parent_id: string | null
  changed_by?: string | null
}
interface Entry extends ItemRef {
  /** Who changed it last, as shown. Null for a sole member and for older records. */
  changed_by?: string | null
  updated_at: string
  revision: number
}
export interface Feature extends Entry {
  summary: string
  criteria?: string
  has_criteria?: boolean
  stamp?: string
  status: FeatureStatus
  stream_id: string | null
  changed_at: string | null
  /** Delivered and still open: `left` says what is missing, `built` that the next release ships it, unless it `waits`. Neither: not verified yet. */
  delivered?: { left?: string; built?: true; waits?: CardWait } | null
  /** The release that shipped it, or that has the `parts` (spec titles) built so far. */
  release?: { version: string; parts: string[] } | null
  blockers: string[]
  decisions: string[]
  decision_refs: (ItemRef & { later?: true })[]
}
/** What delivered work of an open card waits for, where nothing is left of it. */
export const awaits = (feature: Feature) => feature.delivered?.built
  ? feature.delivered.waits?.text ?? 'Ships with the next release'
  : 'Awaiting verification'
/** The release with this card's work. While the card is open: what of it is in there. */
export function inRelease({ status, release }: Feature) {
  if (!release) return ''
  const parts = status === 'shipped' ? '' : release.parts.join(', ')
  return 'In release ' + release.version + (parts && ': ' + parts)
}
export function featureScope(feature: Feature) {
  return [feature.title, feature.summary].filter(Boolean).join('\n')
}
export interface SplitProposal {
  run: string
  cards: Feature[]
  children: { name: string; purpose: string; features: string[] }[]
}
export interface PlanDoc extends Entry {
  kind: 'spec' | 'doc'
  feature_id: string | null
  feature_ref?: ItemRef | null
  retired: boolean
  frozen: boolean
  /** A checklist an earlier release made from v1's spec tasks. */
  task_list?: boolean
}
export type SavedDoc = PlanDoc & { body: string }
export interface SpecReview {
  id: string
  conversation_id: string
  document_id: string
  number: number | null
  feature_id: string | null
  feature_ref: ItemRef | null
  revision: number
  title: string
  created_at: string
  status: Status
  answered: boolean
}
export function reviewStatus({ status, answered }: SpecReview) {
  if (status === 'complete') return answered ? 'Reply received' : 'No reply'
  return status[0].toUpperCase() + status.slice(1)
}
export const activeDocument = (doc: PlanDoc) => !doc.retired && !doc.frozen
export const frozenLabel = (doc: PlanDoc) => doc.kind === 'spec' ? 'Frozen spec' : 'Frozen document'
export type Priority = 'high' | 'medium' | 'low'
export const priorities: Record<Priority, string> = { high: 'High', medium: 'Medium', low: 'Low' }
/** Who is next on an open flag: a person, an agent, or something outside the project. */
export type Next = 'you' | 'agent' | 'outside'
export const nextUp: Record<Next, string> = { you: 'You', agent: 'An agent', outside: 'Something outside' }
export interface Flag extends Entry {
  body: string
  feature_id: string | null
  /** Its own stream, which counts while its feature has none. */
  stream_id: string | null
  resolved: boolean
  priority: Priority
  next_up: Next
  /** What a role says became of it. PLN closes. */
  reported: 'fixed' | 'duplicate' | null
}
export interface FeatureRun extends WorkRefs {
  id: string
  conversation_id: string
  feature_id: string
  kind: Kind
  status: Status
  created_at: string
}
export interface Plan {
  streams: Stream[]
  features: Feature[]
  docs: PlanDoc[]
  flags: Flag[]
  runs: FeatureRun[]
}
export type CardDelivery = Pick<Feature, 'id' | 'delivered' | 'release'>
export const emptyPlan: Plan = { streams: [], features: [], docs: [], flags: [], runs: [] }

// The first line is already visible in the numbered heading. Leave
// formatted Markdown intact, including links on a single-line ruling.
export function rulingText({ title, body }: Pick<Decision, 'title' | 'body'>) {
  if (!/^[\p{L}\p{N} ,.!?'’…-]+$/u.test(title)) return body
  if (body === title) return ''
  if (body.startsWith(title + '\n\n')) return body.slice(title.length).trimStart()
  const heading = /^#{1,6} +([^\r\n]+)\r?\n/.exec(body)
  return heading?.[1] === title ? body.slice(heading[0].length) : body
}
