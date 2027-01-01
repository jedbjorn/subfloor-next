import { reference, type WorkRef } from './references'
import type { Fallback, Lead as ModelLead } from './models.svelte'
import { botLabel, type BotSource, type GitHubSettings, type Receipt } from './github'

export type Lead = ModelLead & { fallback?: Fallback | null }
/** `owner`: the server owner looks, who alone connects events and alerts. */
export type Dashboard = { revision: number; roster_revision: string; lead: Lead | null; owner: boolean; projects: Project[] }
type Coverage = 'never' | 'incomplete' | 'complete'
export type AlertSetting = { enabled: boolean }
type Notifications = AlertSetting & {
  revision: string
  availability: 'unconfigured' | 'unpaired' | 'invalid' | 'changed' | 'ready'
  last: { kind: 'integration' | 'blocked' | 'deployment'; at_ms: number; status: 'accepted' | 'unconfirmed' } | null
}
export type EventSetting =
  | { revision: string; action: 'off' }
  | { revision: string; action: 'sync' | 'prepare' | 'verify_pr' | 'prepare_and_verify'; repository_id: string; installation_id: string }
export type GitHubEvents = {
  revision: string; action: EventSetting['action']; availability: 'unconfigured' | 'invalid' | 'changed' | 'ready'
  repository_id: string | null; installation_id: string | null; today: number
  last: (Pick<Item, 'source' | 'number' | 'run_id' | 'work_ref' | 'package' | 'ecosystem'> & {
    at_ms: number; status: 'held' | 'queued' | 'synced'; reason: string
  }) | null
}
export type Project = {
  id: string; name: string; repository: string; github_revision: number; revision: number
  pr_local: boolean; ci: GitHubSettings['ci']
  environment_revision: number; mode: Mode; run_by: string | null; dev: string; verify: string; live_drive: string; paused: boolean
  check_labels?: string[]
  checked_ms: number | null; alerts: Coverage; prs: Coverage; items: Item[]; notify?: Notifications; events?: GitHubEvents
}
export type Item = {
  id: string; source: 'alert' | 'pr'; number: number; state: keyof typeof states
  ecosystem: string | null; package: string | null; manifest: string | null; advisory: string | null
  severity: string | null; version: string | null; head: string | null; base: string | null
  checked_ms: number; run_id: string | null; conversation_id: string | null; can_prepare: boolean
  /** For an alert: the open pull requests that update the same package. */
  covered_by?: number[] | null
  can_verify: boolean; hold: string | null
  bot_pr: (Omit<BotSource, 'repository'> & { local: boolean; receipt: Receipt | null }) | null
  work_ref?: WorkRef | null
}

export function samePR(item: Item) {
  const source = item.bot_pr
  return !!source && item.number === source.number && item.head === source.head && item.base === source.base
}

export function integrationReady(p: Project, item: Item) {
  if (item.state !== 'integration') return false
  if (item.source === 'alert') return complete(p)
  const source = item.bot_pr
  const receipt = source?.receipt
  return p.prs === 'complete' && !item.hold && !!source && samePR(item) && !source.local &&
    receipt?.ready === true && !receipt.stale && receipt.result === 'match' && receipt.number === source.number &&
    receipt.base === source.base && receipt.head === source.head && receipt.tree === source.tree
}

export function sourceLabel(p: Project, item: Item | NonNullable<GitHubEvents['last']>) {
  if (item.source === 'pr') {
    if ('bot_pr' in item && item.bot_pr && samePR(item)) return botLabel(item.bot_pr)
    if (item.package && item.ecosystem) return botLabel({ number: item.number, package: item.package, ecosystem: item.ecosystem })
    return reference({ number: item.number, title: p.repository }, 'PR')
  }
  // A held event may have no verified package. Never borrow a later scan.
  const title = item.package && item.ecosystem ? item.package + ' (' + item.ecosystem + ')' : p.repository
  return reference({ number: item.number, title }, 'Alert')
}
export const states = {
  open: 'Open', queued: 'Queued', running: 'In progress', blocked: 'Needs attention',
  integration: 'Ready for integration', closed: 'No longer open', tracked: 'Tracked together',
}
export const modes = {
  off: 'Off', track: 'Track only', prepare: 'Reviewed fixes', drive: 'Fixes + Live drive',
}
export type Mode = keyof typeof modes
export type Edit = { kind: 'lead' } | { kind: 'mode'; project: Project } | { kind: 'work'; project: Project; item?: Item }
export type Action = { lead: Lead } | { operation: 'set'; mode: Mode } | { operation: 'sync' | 'pickup' } | { operation: 'prepare' | 'verify_pr'; item: string }

export function preparing(mode: Mode) { return mode === 'prepare' || mode === 'drive' }
export function active(item: Item) { return item.state === 'running' || item.state === 'queued' }
export function complete(p: Project) { return p.prs === 'complete' && p.alerts === 'complete' }
export function hasPR(p: Project) { return p.items.some(i => i.state !== 'closed' && i.source === 'pr') }
export function github(p: Project, item: Pick<Item, 'source' | 'number'>) {
  return 'https://github.com/' + p.repository + (item.source === 'pr' ? '/pull/' : '/security/dependabot/') + item.number
}
export function revisions(d: Dashboard, p: Project) {
  return { revision: p.revision, environment_revision: p.environment_revision,
    github_revision: p.github_revision, model_revision: d.revision }
}
