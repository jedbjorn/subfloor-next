import { active } from './api.ts'
import type { Project } from './api.ts'
import { activeDocument, featureScope, type Feature, type Plan } from './planning.ts'

export type SprintCommand = { selector: string; drive: boolean; explicitDrive?: boolean; issue?: string }

const uuid = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i
const number = /^#?[1-9]\d*$/
const usage = 'Choose a feature by number and finish with “go”. Try “sprint. feature 42. go” or “/sprint #42”.'

// Match only a complete, single-line instruction. A recognizable unfinished
// command gets help in the composer, so Enter never sends it as a paid Ask.
export function sprintCommand(text: string): SprintCommand | undefined {
  if (/[\r\n\u2028\u2029?？]/.test(text)) return
  const line = text.trim()
  const slash = /^\/sprint(?:\s|$)/i.test(line)
  if (!slash && !/^sprint\.?(?:\s+(?:feature\b|#|(?:\d+\.?\s+)?go[.!]?$|\d+$)|$)/i.test(line)) return
  const incomplete = { selector: '', drive: false, issue: usage }
  const prefix = slash ? /^\/sprint\s+(?:feature\s+)?/i : /^sprint\.?\s+feature\s+/i
  if (!prefix.test(line) || line.length > 1024) return incomplete
  let body = line.replace(prefix, '').replace(/[.!]$/, '').trim()
  const drive = /\s+with(?:out)?\s+live\s+drive$/i
  const exclude = /\s+without\s+live\s+drive(?:\.?\s+go)?$/i.test(body)
  const go = /\.?\s+go$/i
  const after = drive.test(body)
  if (after) body = body.replace(drive, '').replace(/\.$/, '')
  const explicit = go.test(body)
  if (explicit) body = body.replace(go, '')
  const before = !after && /^#?\d+\s+with(?:out)?\s+live\s+drive$/i.test(body)
  if (before) body = body.replace(drive, '')
  const selector = body.trim()
  if (!selector || /^(go|with(?:out)?\s+live\s+drive)$/i.test(selector)) return incomplete
  const byId = number.test(selector) || uuid.test(selector)
  if (!byId && /^(?:#|[+-]?\d)|["“”]|(?:^|\s)go[.!]?\s/i.test(selector)) return incomplete
  const issue = explicit || (slash && byId) ? undefined : usage
  return { selector, drive: (before || after) && !exclude, explicitDrive: before || after, issue }
}

export function matchFeatures(selector: string, features: Feature[]) {
  if (!selector) return []
  if (number.test(selector)) return features.filter(f => String(f.number) === selector.replace(/^#/, ''))
  if (uuid.test(selector)) return features.filter(f => f.id === selector.toLowerCase())
  return features.filter(f => f.title.toLowerCase() === selector.toLowerCase())
}

export function sprintScope(command: SprintCommand, plan: Plan, project: Project) {
  const matches = matchFeatures(command.selector, plan.features)
  const feature = matches.length === 1 ? matches[0] : undefined
  const occupied = feature && plan.runs.find(r => r.feature_id === feature.id && r.kind === 'sprint' && active(r.status))
  const specs = plan.docs.filter(d => feature && d.feature_id === feature.id && d.kind === 'spec' && activeDocument(d))
  function problem() {
    if (command.issue) return command.issue
    if (!feature) return matches.length ? 'Several features share this title. Choose a number.'
      : 'No matching feature in ' + project.name + '. Use a Roadmap number or exact title.'
    if (!Number.isSafeInteger(feature.number) || feature.number < 1) return 'Refresh the Roadmap to check the feature number.'
    if (project.mode !== 'team') return 'Full sprints need Team mode. Check project settings.'
    if (occupied) return 'A sprint is already underway for this feature.'
    if (feature.status === 'retired' || feature.status === 'shipped') return 'This feature is ' + feature.status + '. Check its Roadmap status.'
    const blocker = feature.blockers.find(id => plan.features.find(f => f.id === id)?.status !== 'shipped')
    if (blocker) {
      const other = plan.features.find(f => f.id === blocker)
      return other ? 'Waiting for #' + other.number + ' ' + other.title + ' to ship.' : 'Check the unresolved blockers on this feature.'
    }
    if (!feature.criteria.trim()) return 'Save acceptance criteria on this feature first.'
    const prompt = featureScope(feature).trim() + '\n\nAcceptance criteria\n' + feature.criteria.trim()
    if (new TextEncoder().encode(prompt).length > 32768) return 'Shorten the saved scope and criteria to 32 KiB combined.'
    if (specs.length > 8) return 'Review supports up to 8 active specs. Check the linked specs.'
    if (project.dev_paused) return project.dev + ' is paused. Wait for maintenance to finish.'
    if (!project.verify.trim()) return 'Save a verification command on ' + project.dev + ' for independent review.'
    if (command.drive && !project.live_drive?.trim()) return 'Save a Live drive scenario on ' + project.dev + ' first.'
  }
  return { feature, matches, occupied, specs, drive: command.drive, issue: problem() }
}
