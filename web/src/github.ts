import { reference } from './references'

export const modes = { off: 'Off', advisory: 'Advisory', required: 'Required' }
export type BotSource = {
  number: number; package: string; from: string; to: string
  /** Records without it are npm. */
  ecosystem?: string
  /** What it changes, where it is more than one direct npm package. */
  files?: string[]
  base: string; head: string; tree: string; repository: string
}

export function botLabel(source: Pick<BotSource, 'number' | 'package' | 'ecosystem'>) {
  return reference({ number: source.number, title: source.package + ' (' + (source.ecosystem ?? 'npm') + ')' }, 'PR')
}

// Only the original tree can use the Dependabot PR. A repaired tree
// can be handed off through a separate PR, or checked locally.
export function acceptsPR(source: BotSource | undefined, candidate: { base: string; tree: string },
  repository: string, number: number) {
  if (!source) return true
  if (candidate.tree !== source.tree) return number !== source.number
  return number === source.number && candidate.base === source.base &&
    repository.toLowerCase() === source.repository.toLowerCase()
}
export type CheckKey = { source: 'check' | 'status'; name: string; issuer: number }
export type GitHubSettings = {
  revision: number; repository: string; can_bind: boolean; can_edit: boolean
  ci: keyof typeof modes; required: CheckKey[]
}
export type Receipt = {
  id: string; number: number; checked_ms: number; stale: boolean; ready: boolean
  head: string | null; tree: string | null; base: string | null
  result: 'match' | 'changed' | 'base_moved' | 'wrong_parent' | 'wrong_tree' | 'draft' | 'closed' | 'merged' | 'fork' | 'unavailable' | 'unconfirmed'
  ci: 'off' | 'skipped' | 'complete' | 'incomplete'
  checks: (CheckKey & { required: boolean; state: 'success' | 'failure' | 'pending' | 'missing' | 'unknown' | 'ambiguous' })[]
}
export type Handoff = {
  settings: GitHubSettings; base: string; tree: string
  receipt: Receipt | null; previous: Receipt | null
}

export function sourceLabel(key: CheckKey) {
  return (key.source === 'check' ? 'Check · App ' : 'Status · Creator ') + key.issuer
}
