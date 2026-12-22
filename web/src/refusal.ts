// Words for work the secret check kept from GitHub. The server never sends a
// value; a finding is a place and a kind.
import type { Refusal, RefusalFinding } from './api'

/** "src/app.ts:12 · unsent commit 0123456789ab" */
export function findingPlace(finding: RefusalFinding) {
  const line = finding.line ? ':' + finding.line : ''
  return finding.place + line + (finding.commit ? ' · unsent commit ' + finding.commit : '')
}

export function findingKind(finding: RefusalFinding) {
  if (finding.kind) return 'Looks like a real ' + finding.kind
  return 'Vault value' + (finding.name ? ' · ' + finding.name : '')
}

/** What the check found, in one line. */
export function refusalLine(refusal: Refusal) {
  const n = refusal.findings.length
  return 'Not sent to GitHub: ' + (n === 1 ? 'a secret' : n + ' secrets') + ' found'
}

/** One Allow per value, on its first place. */
export function allowable(refusal: Refusal) {
  const first = new Map<string, number>()
  refusal.findings.forEach((f, i) => { if (f.key && !first.has(f.key)) first.set(f.key, i) })
  return new Set(first.values())
}
