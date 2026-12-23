// What teammates have in progress: the person, the feature and the stage.
// The server sends nothing else about work in someone else's chats.
import { timestamp } from './api.ts'
import type { StatusState } from './lib/ui/status/states'
import { featureLabel, type ItemRef } from './references.ts'

export interface TeamWork {
  by: string
  kind: 'build' | 'mini-sprint' | 'sprint'
  stage: 'queued' | 'planning' | 'building' | 'review' | 'finishing' | 'waiting' | 'paused'
  feature: ItemRef | null
  started_at: string
}

const kinds = { build: 'Quick fix', 'mini-sprint': 'Mini-sprint', sprint: 'Sprint' }

export const teamStages: Record<TeamWork['stage'], { state: StatusState; label: string }> = {
  queued: { state: 'waiting', label: 'Queued' },
  planning: { state: 'working', label: 'Planning' },
  building: { state: 'working', label: 'Building' },
  review: { state: 'review', label: 'In review' },
  finishing: { state: 'working', label: 'Finishing' },
  waiting: { state: 'waiting', label: 'Waiting on them' },
  paused: { state: 'waiting', label: 'Paused' },
}

/** "Sprint · Feature #4 · Sign in · In review · started 14:02" */
export function workDetail(work: TeamWork, withFeature = true) {
  return [kinds[work.kind], withFeature && work.feature && featureLabel(work.feature),
    teamStages[work.stage].label, 'started ' + timestamp(work.started_at)].filter(Boolean).join(' · ')
}
