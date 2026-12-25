import type { Environment } from './environments'
import type { CheckReceipt, DriveReceipt } from './api'
import type { GitHubSettings, Receipt } from './github'

export const decisions = {
  needed: 'Needs my deployment',
  none: 'No deployment needed',
  released: 'Released externally',
}
export type Decision = keyof typeof decisions
export const statuses = {
  queued: 'Queued', running: 'Checking on dev', passed: 'Dev check passed',
  cancelled: 'Check cancelled', blocked: 'Check blocked', failed: 'Check failed',
}

type Target = Pick<Environment, 'id' | 'name' | 'kind' | 'platform' | 'packs' | 'verify' | 'live_drive' | 'revision'> & {
  machine_revision: number
  check_labels?: string[]
}
type Source = {
  base: string; tree: string; target: Target
  github: Pick<GitHubSettings, 'repository' | 'ci' | 'required' | 'revision'> & {
    number: number | null; head: string | null
  }
}
export type Check = Source & {
  id: string; status: keyof typeof statuses; detail: string; cancel_requested: boolean
  created_at: string; finished_at: string | null; commit: string; number: number | null
  merge: (Pick<Receipt, 'ready' | 'ci' | 'checks' | 'head'> & { result: string; checked_at: string }) | null
  passed: boolean | null; log: string
  checks?: CheckReceipt[]
  drive: (Omit<DriveReceipt, 'proofs'> & {
    proofs: (DriveReceipt['proofs'][number] & { expires_at: string | null; available: boolean; moved?: boolean })[]
  }) | null
  current: boolean; stale: string | null
  decisions: { id: string; decision: Decision; confirmed_at: string }[]
}
export type Preview = Source & {
  revision: string; commit: string | null; head_tree: string | null
  maintenance: boolean; blocked: string | null; checks: Check[]
}
