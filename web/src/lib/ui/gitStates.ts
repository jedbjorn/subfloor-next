// How work stands with GitHub, as an icon: the states, their words and which
// one speaks for several. Green and purple belong to pull requests only.
export type GitState = 'failed' | 'unstable' | 'missing' | 'ready' | 'merged' | 'closed' | 'off'

/** The usual words. A list says more: what it waits for, or which check failed. */
export const gitStates: Record<GitState, { label: string; tone: 'red' | 'yellow' | 'green' | 'purple' | 'grey' | 'none' }> = {
  failed: { label: 'Checks failed', tone: 'red' },
  off: { label: 'GitHub not connected', tone: 'none' },
  unstable: { label: 'Not settled yet', tone: 'yellow' },
  missing: { label: 'No pull request', tone: 'yellow' },
  ready: { label: 'Ready to merge', tone: 'green' },
  closed: { label: 'Closed without merging', tone: 'grey' },
  merged: { label: 'Merged', tone: 'purple' },
}

const order = Object.keys(gitStates) as GitState[]

/** The one an icon shows for several: what is merged speaks only when all are. */
export function worstGit(list: GitState[]): GitState | undefined {
  return list.reduce<GitState | undefined>((a, b) => a === undefined || order.indexOf(b) < order.indexOf(a) ? b : a, undefined)
}
