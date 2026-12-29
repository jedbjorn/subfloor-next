// Words for exposure findings: a secret reached an agent's context.
// The server never sends a value; these only name the kind and the place.
import type { Exposure, ExposureDirection, ExposurePlace } from './api'

export const directionLabels: Record<ExposureDirection, string> = {
  file: 'from a file',
  command: 'command output',
  person: 'sent in chat',
  model: 'written by the agent',
  host: 'written by the server',
}

/** The detector's rule names, as a person reads them. */
const ruleLabels: Record<string, string> = {
  'password or token assignment': 'password',
}

export function ruleLabel(rule = '') {
  return ruleLabels[rule] ?? rule
}

/** Where: "chat Fix login", "DevOps" or "the server". */
export function placeName(place: ExposurePlace | undefined) {
  if (!place?.chat) return 'the server'
  if (place.role === 'OPS') return 'DevOps'
  return 'chat ' + (place.chat_title || 'untitled')
}

/** "(command output, cargo test)" */
export function placeDetail(place: ExposurePlace | undefined) {
  if (!place) return ''
  const parts = [directionLabels[place.direction]]
  if (place.detail) parts.push(place.detail)
  return '(' + parts.join(', ') + ')'
}

/** The one line a finding reads as. */
export function headline(finding: Exposure) {
  if (finding.kind === 'vault') {
    if (finding.entry_exists === false) return 'Key exposed to an agent. Its vault entry is gone.'
    if (finding.status === 'handled') return 'Key exposed to an agent: ' + (finding.entry_name ?? 'a vault entry') + '.'
    return 'Key exposed to an agent. Rotate ' + (finding.entry_name ?? 'it') + '.'
  }
  const last = finding.places[0]
  return 'Possible ' + ruleLabel(finding.rule) + ' seen in ' + placeName(last) + ' ' + placeDetail(last) + '.'
}

/** "Seen 3 times" or "" for once. */
export function seenCount(finding: Exposure) {
  return finding.count > 1 ? 'Seen ' + finding.count + ' times' : ''
}

/** "Handled by alice" / "Closed by rotation". */
export function handledLine(finding: Exposure) {
  if (finding.status !== 'handled') return ''
  return finding.handled_by === 'rotation' ? 'Closed by rotation' : 'Handled by ' + (finding.handled_by ?? 'someone')
}

/** Handled findings in the order they were dealt with, not last seen. */
export function handledHistory(findings: Exposure[]) {
  const at = (finding: Exposure) => finding.handled_at ? Date.parse(finding.handled_at) : 0
  return findings.filter(f => f.status === 'handled').sort((a, b) => at(b) - at(a))
}

/** Runs with an open finding, for the small mark beside a turn. */
export function exposedRuns(findings: Exposure[]) {
  const runs = new Set<string>()
  for (const f of findings) {
    if (f.status !== 'open') continue
    for (const p of f.places) if (p.run) runs.add(p.run)
  }
  return runs
}

/** Where the Rotate button goes: the entry's vault, global or the project's tokens. */
export function rotateRoute(finding: Exposure) {
  if (finding.kind !== 'vault' || !finding.entry_id || finding.entry_exists === false) return undefined
  return finding.entry_project
    ? { tab: 'Settings' as const, project: finding.entry_project, settings: 'tokens' as const, rotate: finding.entry_id }
    : { global: 'vault' as const, rotate: finding.entry_id }
}
