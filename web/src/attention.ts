// One notification vocabulary for the drawer, its projects and settings.
// Highest level wins when rolling up.
import type { ProjectBadge } from './api'

export type Level = 'red' | 'amber' | 'blue' | 'green' | 'none'
export type Area = 'connections' | 'vault' | 'research' | 'tokens' | 'server' | 'github' | 'exposure' | 'devops' | 'evidence' | 'audit'
/** One settings-level item from GET /api/attention. */
export type AttentionItem = {
  area: Area
  source: string
  level: 'green' | 'amber' | 'red'
  until?: number
  project?: string
  /** When the condition began (Unix seconds), for "since 14:02". */
  since?: number
  /** Area evidence: one feature's files, deleted at `until`. */
  evidence?: { feature: string; number: number; title: string; files: number; bytes: number }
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
  /** Project-scoped settings items (tokens and GitHub), per project. */
  projectSettings: Record<string, Level>
  /** Project tokens alone, per project (Settings → Tokens). */
  projectTokens: Record<string, Level>
  /** GitHub can't be read for a project's pull requests (Settings → GitHub). */
  projectGithub: Record<string, Level>
  /** The owner's Server machines: test boxes and add-ons that need a look. */
  server: Level
  /** DevOps waits for the owner: a connection to approve or a question. */
  devops: Level
  /** The audit after a release, per project (Settings → Releases). */
  projectReleases: Record<string, Level>
  /** Something public that should not be, not yet settled (Check in). */
  leak: Level
  /** Secrets seen in an agent's context, not yet handled (Check in). */
  exposure: Level
  /** Feature files about to be deleted (Check in), and the same per project. */
  evidence: Level
  projectEvidence: Record<string, Level>
}

/** A newer server version: shown with the version card in Global settings, which needs no project. */
const update = (item: AttentionItem) => item.source === 'server-update'

/** What the owner's Server machines badge describes: test boxes, add-on components, or both. */
export function serverLabel(items: AttentionItem[]) {
  const server = items.filter(i => i.area === 'server' && !update(i))
  const boxes = server.some(i => i.source.startsWith('test-box'))
  const addons = server.some(i => i.source.startsWith('addon-'))
  if (boxes && addons) return 'Server needs a look'
  if (boxes && server.every(i => i.source === 'test-box-setup')) return 'Test box setup needs attention'
  return addons ? 'Add-on needs a look' : 'Test box needs a look'
}

/** What the vault as a whole asks of the server owner, and the way to it in the drawer and Check in. */
export function vaultNotice(items: AttentionItem[]): { text: string; level: Level } | undefined {
  if (items.some(i => i.source === 'vault-closed')) return { text: 'Vault closed', level: 'red' }
  if (items.some(i => i.source === 'vault-unprotected')) return { text: 'Protect your keys', level: 'amber' }
}

/** What the badge on the DevOps entry stands for. */
export function devopsLabel(items: AttentionItem[]) {
  const asks = (source: string) => items.some(i => i.area === 'devops' && i.source === source)
  if (asks('trust-approval')) return 'A machine waits for your approval'
  return 'DevOps has a question'
}

export function rollup(badges: Record<string, ProjectBadge>, items: AttentionItem[]): Rollup {
  const areas: Rollup['areas'] = { connections: 'none', vault: 'none', research: 'none', server: 'none' }
  const activity: Record<string, Level> = {}
  const projectSettings: Record<string, Level> = {}
  const projectTokens: Record<string, Level> = {}
  const projectGithub: Record<string, Level> = {}
  let settings: Level = 'none'
  let server: Level = 'none'
  let exposure: Level = 'none'
  let devops: Level = 'none'
  let evidence: Level = 'none'
  const projectEvidence: Record<string, Level> = {}
  const projectReleases: Record<string, Level> = {}
  let leak: Level = 'none'
  for (const [id, badge] of Object.entries(badges)) activity[id] = projectLevel(badge)
  for (const item of items) {
    if (update(item)) {
      areas.server = highest(areas.server, item.level)
      settings = highest(settings, item.level)
    } else if (item.area === 'exposure') {
      exposure = highest(exposure, item.level)
    } else if (item.area === 'devops') {
      devops = highest(devops, item.level)
    } else if (item.area === 'server') {
      server = highest(server, item.level)
    } else if (item.area === 'evidence') {
      evidence = highest(evidence, item.level)
      if (item.project) projectEvidence[item.project] = highest(projectEvidence[item.project], item.level)
    } else if (item.area === 'audit') {
      if (item.level === 'red') leak = 'red'
      if (item.project) projectReleases[item.project] = highest(projectReleases[item.project], item.level)
    } else if (item.project) {
      projectSettings[item.project] = highest(projectSettings[item.project], item.level)
      const own = item.area === 'github' ? projectGithub : projectTokens
      own[item.project] = highest(own[item.project], item.level)
    } else if (item.area === 'connections' || item.area === 'vault' || item.area === 'research') {
      areas[item.area] = highest(areas[item.area], item.level)
      settings = highest(settings, item.level)
    }
  }
  // Good news from an audit never hides what the other settings say.
  for (const [id, level] of Object.entries(projectReleases)) projectSettings[id] = highest(projectSettings[id], level)
  const drawer = highest(settings, server, exposure, devops, evidence, ...Object.values(activity), ...Object.values(projectSettings))
  return { drawer, settings, areas, activity, projectSettings, projectTokens, projectGithub, server, exposure, devops, evidence, projectEvidence, projectReleases, leak }
}

/** The words for a project's settings badge in the drawer. */
export function projectSettingsLabel(project: string, levels: Rollup) {
  const audit = levels.projectReleases[project] ?? 'none'
  if (audit !== 'none' && highest(audit, levels.projectGithub[project], levels.projectTokens[project]) === audit) {
    return audit === 'red' ? 'Public leak' : audit === 'amber' ? 'Audit failed' : 'Audit found nothing'
  }
  const github = levels.projectGithub[project] ?? 'none'
  if (github !== 'none' && highest(github, levels.projectTokens[project]) === github) {
    return github === 'red' ? 'GitHub access lost' : 'GitHub unreachable'
  }
  return levels.projectTokens[project] === 'red' ? 'Token needs attention now' : 'Rotate a token soon'
}

/** One sentence for Settings → GitHub: what GitHub won't answer and since when. */
export function githubNotice(items: AttentionItem[], project: string, time: (ms: number) => string): string | undefined {
  const mine = items.filter(i => i.area === 'github' && i.project === project)
  const pick = (source: string) => mine.find(i => i.source === source)
  const lost = pick('github-access-lost')
  const since = (i: AttentionItem) => i.since ? ' since ' + time(i.since * 1000) : ''
  if (lost) return 'GitHub access lost' + since(lost) + '. Pull requests are not read until the connection changes or you choose Check now.'
  const down = pick('github-unreachable')
  if (down) return 'GitHub unreachable' + since(down) + '. Pull requests are read again automatically.'
  const limited = pick('github-rate-limited')
  if (limited) return 'GitHub rate limit' + since(limited) + '. Pull requests are read again after the reset.'
  return undefined
}
