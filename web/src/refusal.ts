// Words for what the GitHub check found. The server never sends a value; a
// finding is a place and a kind, and for a private detail its stand-in.
import type { Refusal, RefusalFinding } from './api'

type Found = Pick<Refusal, 'findings'>

/** "src/app.ts:12 · unsent commit 0123456789ab" */
export function findingPlace(finding: RefusalFinding) {
  const line = finding.line ? ':' + finding.line : ''
  return finding.place + line + (finding.commit ? ' · unsent commit ' + finding.commit : '')
}

export function findingKind(finding: RefusalFinding) {
  if (finding.kind && finding.stand_in) return finding.kind[0].toUpperCase() + finding.kind.slice(1) + ' · ' + finding.stand_in
  if (finding.kind) return 'Looks like a real ' + finding.kind
  return 'Vault value' + (finding.name ? ' · ' + finding.name : '')
}

/** What the check found, in one line. */
export function refusalLine(refusal: Found) {
  const n = refusal.findings.length
  const details = refusal.findings.filter(f => f.stand_in).length
  const what = !details ? 'secret' : details === n ? 'private detail' : ''
  return 'Not sent to GitHub: ' + (!what ? n + ' secrets and private details' : n === 1 ? 'a ' + what : n + ' ' + what + 's') + ' found'
}

/** "3 private details replaced" */
export function replacedLine(replaced: Found) {
  const n = replaced.findings.length
  return n === 1 ? '1 private detail replaced' : n + ' private details replaced'
}

/** One Allow per value, on its first place. */
export function allowable(refusal: Found) {
  const first = new Map<string, number>()
  refusal.findings.forEach((f, i) => { if (f.key && !first.has(f.key)) first.set(f.key, i) })
  return new Set(first.values())
}
