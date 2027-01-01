import { api } from './api'
import type { StatusState } from './lib/ui'
import type { Audits } from './releaseAudit'

export type ReleaseFinding = { place: string; line: number | null; kind: string | null; stand_in: string | null; name: string | null; key: string | null }
export type Release = {
  id: string; version: string; tag: string | null; commit: string | null; prerelease: boolean
  status: 'waiting' | 'running' | 'held' | 'failed' | 'published' | 'cancelled'
  /** Where it stands, in one line. */
  line: string
  findings: ReleaseFinding[]
  url: string | null
  files: { name: string; size: number; sha256: string }[]
  by: string; at: number
  can: { stop: boolean; continue: boolean; clean_up: boolean; publish: boolean; allow: boolean }
  log?: string
}
type Step = { name: string; run: string; on: 'server' | 'test box' }
export type Releases = {
  releases: Release[]
  github: boolean
  /** The file in the repository that says how a release is made. */
  file: string
  steps: { plan?: { tag: string; build: Step[]; files: string[]; test: Step[] }; problem?: string } | null
  deploys: boolean
  can_edit: boolean
  /** The leak audits after public releases, for those who may see them. */
  audits: Audits
  key: { line: string; fingerprint: string } | null
}

export const releaseStates: Record<Release['status'], StatusState> = {
  waiting: 'waiting', running: 'working', held: 'you', failed: 'failed', published: 'done', cancelled: 'stopped',
}

export const act = (id: string, action: 'stop' | 'continue' | 'publish') => api<Release>(`/releases/${id}/${action}`, {})
export const allow = (id: string, key: string) => api<Release>(`/releases/${id}/allow`, { key })
