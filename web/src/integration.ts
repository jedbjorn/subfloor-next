import type { Environment } from './environments'
import type { CheckReceipt, DriveReceipt } from './api'
import type { GitHubSettings, Receipt } from './github'

export const decisions = {
  needed: 'Needs my deployment',
  none: 'No deployment needed',
  released: 'Released externally',
}
export const statuses = {
  queued: 'Queued', running: 'Checking on dev', passed: 'Saved check passed',
  cancelled: 'Check cancelled', blocked: 'Check blocked', failed: 'Check failed',
}

type Target = Pick<Environment, 'id' | 'name' | 'kind' | 'platform' | 'packs' | 'verify' | 'live_drive' | 'revision'> & {
  machine_revision: number
  check_labels?: string[]
}
/** One dev check on a merged commit. */
export type Check = {
  base: string; tree: string; target: Target; github: Pick<GitHubSettings, 'repository' | 'ci'>
  id: string; status: keyof typeof statuses; detail: string; cancel_requested: boolean
  created_at: string; finished_at: string | null; commit: string; number: number | null
  merge: (Pick<Receipt, 'ready' | 'ci' | 'checks' | 'head'> & { result: string; checked_at: string }) | null
  passed: boolean | null; log: string
  checks?: CheckReceipt[]
  drive: (Omit<DriveReceipt, 'proofs'> & {
    proofs: (DriveReceipt['proofs'][number] & { expires_at: string | null; available: boolean; moved?: boolean })[]
  }) | null
  current: boolean; stale: string | null
  decisions: { id: string; decision: keyof typeof decisions; confirmed_at: string }[]
}
