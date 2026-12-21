// One notification vocabulary for the drawer, its projects and settings.
// Highest level wins when rolling up.
import type { ProjectBadge } from './api'

export type Level = 'red' | 'amber' | 'blue' | 'green' | 'none'
export type Area = 'connections' | 'vault' | 'research' | 'tokens' | 'server'
/** One settings-level item from GET /api/attention. */
export type AttentionItem = {
  area: Area
  source: string
  level: 'amber' | 'red'
  until?: number
  project?: string
}

const rank: Record<Level, number> = { none: 0, green: 1, blue: 2, amber: 3, red: 4 }

export const levelLabels: Record<Level, string> = {
  red: 'Needs attention now',
  amber: 'Needs attention soon',
  blue: 'Work running',
  green: 'Work finished',
  none: 'Nothing to report',
}

export function highest(...levels: (Level | undefined)[]): Level {
  let top: Level = 'none'
  for (const level of levels) if (level && rank[level] > rank[top]) top = level
  return top
}

export function projectLevel(badge: ProjectBadge | undefined): Level {
  return badge === 'attention' ? 'amber' : badge === 'running' ? 'blue' : badge === 'finished' ? 'green' : 'none'
}

export type Rollup = {
  /** The drawer control: everything inside the drawer. */
  drawer: Level
  /** The Global settings entry: items without a project. */
  settings: Level
  /** Global settings segments; server is a newer server version (Global settings → Server). */
  areas: Record<'connections' | 'vault' | 'research' | 'server', Level>
  /** Project activity, per project. */
  activity: Record<string, Level>
  /** Project-scoped settings items (tokens), per project. */
  projectSettings: Record<string, Level>
  /** The owner's Server machines: test boxes and add-ons that need a look. */
  server: Level
}

/** A newer server version: shown with the version card in Global settings, which needs no project. */
const update = (item: AttentionItem) => item.source === 'server-update'

/** What the owner's Server machines badge describes: test boxes, add-on components, or both. */
export function serverLabel(items: AttentionItem[]) {
  const server = items.filter(i => i.area === 'server' && !update(i))
  const boxes = server.some(i => i.source.startsWith('test-box'))
  const addons = server.some(i => i.source.startsWith('addon-'))
  if (boxes && addons) return 'Server needs a look'
  return addons ? 'Add-on needs a look' : 'Test box needs a look'
}

export function rollup(badges: Record<string, ProjectBadge>, items: AttentionItem[]): Rollup {
  const areas: Rollup['areas'] = { connections: 'none', vault: 'none', research: 'none', server: 'none' }
  const activity: Record<string, Level> = {}
  const projectSettings: Record<string, Level> = {}
  let settings: Level = 'none'
  let server: Level = 'none'
  for (const [id, badge] of Object.entries(badges)) activity[id] = projectLevel(badge)
  for (const item of items) {
    if (update(item)) {
      areas.server = highest(areas.server, item.level)
      settings = highest(settings, item.level)
    } else if (item.area === 'server') {
      server = highest(server, item.level)
    } else if (item.project) {
      projectSettings[item.project] = highest(projectSettings[item.project], item.level)
    } else if (item.area === 'connections' || item.area === 'vault' || item.area === 'research') {
      areas[item.area] = highest(areas[item.area], item.level)
      settings = highest(settings, item.level)
    }
  }
  const drawer = highest(settings, server, ...Object.values(activity), ...Object.values(projectSettings))
  return { drawer, settings, areas, activity, projectSettings, server }
}
