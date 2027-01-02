import type { AttentionItem } from './attention.ts'
import type { Role } from './api.ts'
import { stepNames } from './team.ts'
import { mergeWords } from './merge.ts'

export type State = 'needs' | 'result' | 'paused' | 'running' | 'queued' | 'failed'
export interface Detail {
  role?: Role
  lane?: number
  detail: string
  stage?: string
}
export interface ChatActivity extends Detail {
  state: State
  count: number
  run?: string
}
export interface ActivityPage { total: number; items: Detail[]; revision?: string | null }
export type ProjectActivity = Partial<Record<State, ActivityPage>>

const types: Record<string, string> = { ask: 'Ask', build: 'Quick fix', sprint: 'Sprint', mini: 'Mini-sprint',
  job: 'Background job', check: 'Acceptance check' }
const actions: Record<string, string> = {
  machine_wait: 'Waiting for a busy box',
  question: 'Waiting for your answer', command: 'Allow a command?', merge: mergeWords({wait:'yours'}),
  merge_approval: mergeWords({wait:'approval'}), merge_blocked: mergeWords({wait:'blocked'}),
  merge_overlaps: mergeWords({wait:'yours',why:'overlaps'}), merge_answered: mergeWords({wait:'yours',why:'answered'}),
  launch: 'Review a launch', card: 'Ship the card?', reserve: 'Usage decision needed',
  refusal: 'Kept from GitHub', message: 'A message between roles woke nobody', standstill: 'Waiting for your choice',
  file: 'New file', work: 'Finished work', spec: 'Saved spec', blocked: 'Work blocked', failed: 'Work failed',
}
const labels: Record<State, string> = { needs: 'Needs you', result: 'New result', paused: 'Paused',
  running: 'Running', queued: 'Queued', failed: 'Failed' }

/** Sprint or Mini-sprint: work that runs in stages. */
export const stagedWork = (kind: string) => kind === 'sprint' || kind === 'mini' ? types[kind] : ''

export function describe(state: State, item: Detail, agent = true) {
  const who = agent && item.role ? [item.role, item.lane].filter(Boolean).join(' ') : ''
  const stage = item.stage && stepNames[item.stage]
  const what = actions[item.detail] ?? [types[item.detail], stage,
    state === 'running' && stage ? '' : labels[state]].filter(Boolean).join(' · ')
  return [who, what].filter(Boolean).join(' · ')
}

export type Group = State | 'files' | 'github' | 'tokens' | 'exposure' | 'audit'
export type Signal = {
  state: Group; label: string; total: number; lines: string[]; urgent?: boolean; good?: boolean
  pages?: { state: State; revision: string }
}
const order: State[] = ['needs', 'failed', 'result', 'paused', 'running', 'queued']

/** Each row already represents a distinct item. A refresh replaces the
 * snapshot. A feature reminder is one item regardless of its file count. */
export function groups(activity: ProjectActivity | undefined, reminders: AttentionItem[]): Signal[] {
  const rows: Signal[] = []
  for (const state of order) {
    const group = activity?.[state]
    if (!group?.total) continue
    const lines = group.items.map(item => describe(state, item))
    const row: Signal = { state, label: labels[state], total: group.total, lines }
    if (group.revision && group.total > lines.length) row.pages = { state, revision: group.revision }
    rows.push(row)
  }
  const features = new Set<string>()
  for (const item of reminders) {
    let state: Group, label: string, line: string
    const red = item.level === 'red'
    if (item.area === 'evidence') {
      if (item.evidence && features.has(item.evidence.feature)) continue
      if (item.evidence) features.add(item.evidence.feature)
      state = 'files'
      label = 'Files will be deleted'
      line = item.evidence ? 'Feature #' + item.evidence.number + ' · ' + label : label
    } else if (item.area === 'github') {
      state = 'github'
      line = label = red ? 'GitHub access lost' : 'GitHub unreachable'
    } else if (item.area === 'tokens') {
      state = 'tokens'
      label = red ? 'Token needs attention now' : 'Rotate a token soon'
      line = item.source === 'vault-rejected' ? 'Token rejected' : item.source === 'vault-unreadable'
        ? 'Token unreadable' : item.source === 'vault-expiry' ? 'Token expiring' : 'Rotate a token'
    } else if (item.area === 'exposure') {
      state = 'exposure'
      line = label = 'Review a secret exposure'
    } else if (item.area === 'audit') {
      state = 'audit'
      line = label = red ? 'Public leak' : item.level === 'amber' ? 'Audit failed' : 'Audit found nothing'
    } else continue
    let row = rows.find(row => row.state === state)
    if (!row) {
      row = { state, label, total: 0, lines: [] }
      rows.push(row)
    }
    if (red) { row.urgent = true; row.label = label }
    if (item.level === 'green' && !row.total) row.good = true
    if (item.level !== 'green') row.good = undefined
    row.total++
    row.lines.push(line)
  }
  return rows
}
