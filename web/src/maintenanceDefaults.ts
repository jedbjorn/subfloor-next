import type { Lead, Mode } from './maintenance'
import type { Source } from './api'

export type Entry = {
  id: string; name: string; repository: string; dev: string
  checked: boolean; drive: boolean; paused: boolean; mode: Mode
  pinned: boolean; managed: boolean; fresh: boolean; events: boolean; alerts: boolean
}
export type Roster = { revision: string; mode: Mode | null; lead: Lead | null; projects: Entry[] }
export type Choice = Mode | 'inherit'

export function source(project: Entry, data: Roster): Source {
  if (project.pinned || project.managed) return 'project'
  return data.mode && !project.fresh ? 'global' : 'suggested'
}

export function affected(data: Roster) {
  return data.projects.filter(p => p.repository && !p.pinned && !p.managed)
}

export function issue(p: Entry, mode: Mode, lead: Lead | null) {
  if (!p.repository) return 'Connect this repository in GitHub settings.'
  if (mode === 'off' || mode === 'track') return ''
  if (!lead && !p.managed) return 'Set your maintenance lead before allowing fixes.'
  if (!p.checked) return 'Set up a saved check on ' + p.dev + '.'
  if (mode === 'drive' && !p.drive) return 'Save a Live drive scenario on ' + p.dev + '.'
  return ''
}

export function impact(p: Entry, mode: Mode) {
  if (p.mode === mode) return ''
  const changes = [p.events && 'GitHub events', p.alerts && 'ntfy alerts'].filter(Boolean).join(' and ')
  return [
    (p.mode === 'prepare' || p.mode === 'drive') && 'Pending fixes will need a fresh review.',
    changes && 'Turns off ' + changes + '.',
  ].filter(Boolean).join(' ')
}
