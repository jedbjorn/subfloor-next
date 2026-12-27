// Whether work reached GitHub: the server's facts about pull requests and the
// connection turned into states of `lib/ui/gitStates`, with their few words.
import { worstGit, type GitState } from './lib/ui/gitStates.ts'
import { clock, type PullWatch } from './prWatch.ts'

type PullFacts = Pick<PullWatch, 'state' | 'draft' | 'reviewed' | 'head_moved' | 'checks' | 'mergeable' | 'problem'>
export type Pull = PullFacts & {
  number: number
  url: string
  title: string | null
  /** The run that opened it here. */
  run?: string
  author?: string | null
  /** The person's own chat it belongs to. */
  conversation_id?: string | null
}

/** What a chat in the list knows of its work on GitHub. */
export type ChatGit = { pulls?: Pull[]; work?: { run: string; stands: 'changed' | 'approved' | 'merged' } }

export type GitHubReason = 'no_remote' | 'no_access' | 'signed_out' | 'unreachable' | 'disconnected'

/** Where a project stands with GitHub. */
export type GitHubLink = {
  /** Empty while it is not connected. */
  repository: string
  /** Connected by itself, from the checkout's remote. */
  adopted: boolean
  /** The repository the checkout's remote names, or empty. */
  found: string
  reason?: GitHubReason | null
}

/** One project of Check in's list. */
export type ProjectPulls = {
  id: string
  name: string
  github: GitHubLink
  /** Finished work of the person's own chats without a pull request. */
  work: { conversation_id: string; run: string; title: string }[]
  pulls: Pull[]
  /** Open on GitHub beyond the ones listed. */
  more: number
  read_at: number | null
  reading: boolean
  problem: { kind: 'unreachable' | 'rate_limited' | 'access_lost'; since: number } | null
}

const problems = { access_lost: 'GitHub access lost', rate_limited: 'GitHub asked to wait', unreachable: 'GitHub unreachable' }

export function problemWords(p: NonNullable<Pull['problem']>, time = clock) {
  return problems[p.kind] + ' since ' + time(p.since)
}

/** How one pull request stands and, in a few words, why. */
export function pullState<T extends PullFacts>(p: T, time = clock): { state: GitState; words: string } {
  if (p.state === 'merged') return { state: 'merged', words: 'Merged' }
  if (p.state === 'closed') return { state: 'closed', words: 'Closed without merging' }
  if (p.checks.state === 'red') {
    return { state: 'failed', words: ['Checks failed', p.checks.failing.join(', ')].filter(Boolean).join(' · ') }
  }
  const wait = p.problem ? problemWords(p.problem, time)
    : p.mergeable === 'dirty' ? 'Merge conflicts'
    : !p.reviewed ? (p.draft ? 'Draft · Not reviewed' : 'Not reviewed')
    : p.head_moved ? 'New commits since approval'
    : p.checks.state === 'pending' ? (p.checks.total ? `Checks running · ${p.checks.done} of ${p.checks.total}` : 'Waiting for checks')
    : p.draft ? 'Draft'
    : p.mergeable === 'behind' ? 'Behind the base branch'
    : p.mergeable === 'blocked' ? 'Blocked by repository rules' : ''
  return wait ? { state: 'unstable', words: wait } : { state: 'ready', words: 'Ready to merge' }
}

/** Why a project is not connected. */
export const reasons: Record<GitHubReason, string> = {
  no_remote: 'The project folder names no GitHub repository.',
  no_access: 'The server’s GitHub sign-in can’t push to this repository.',
  signed_out: 'The server is not signed in to GitHub.',
  unreachable: 'GitHub didn’t answer.',
  disconnected: 'It was disconnected.',
}

/** Said once where a project's repository is shown. */
export const ADOPTED = 'Found in the project folder.'

export const NOT_CONNECTED = 'GitHub not connected'

/** The tooltip of the icon with the cross: why, and who can do something about it. */
export function offWords(github: GitHubLink, canConnect: boolean) {
  return [NOT_CONNECTED, github.reason ? reasons[github.reason].replace(/\.$/, '') : '', canConnect ? '' : 'Only the server owner can connect it']
    .filter(Boolean).join(' · ')
}

/** A line of a chat's list. */
export type GitEntry = { key: string; state: GitState; words: string; title: string; url?: string; run?: string }

/** Everything a chat's icon stands for, the newest first. */
export function gitEntries(git: ChatGit | undefined, github: GitHubLink, time = clock): GitEntry[] {
  const list: GitEntry[] = (git?.pulls ?? []).map(p => ({
    key: '#' + p.number + p.url, url: p.url, run: p.run, title: '#' + p.number + (p.title ? ' ' + p.title : ''), ...pullState(p, time),
  }))
  const work = git?.work
  if (work?.stands === 'merged') {
    list.unshift({ key: 'work', state: 'merged', title: 'Latest work', words: 'Merged', run: work.run })
  } else if (work && !github.repository) {
    list.unshift({ key: 'work', state: 'off', title: NOT_CONNECTED, words: github.reason ? reasons[github.reason] : '' })
  } else if (work?.stands === 'approved') {
    list.unshift({ key: 'work', state: 'missing', title: 'Latest work', words: 'No pull request', run: work.run })
  }
  return list
}

/** What the icon says when it stands alone. */
export function gitName(list: GitEntry[]) {
  const state = worstGit(list.map(e => e.state))!
  const first = list.find(e => e.state === state)!
  if (list.length === 1) return first.url ? first.title.split(' ')[0] + ' · ' + first.words : first.words || first.title
  const pulls = list.filter(e => e.url).length
  return (pulls ? pulls + (pulls === 1 ? ' pull request' : ' pull requests') + ' · ' : '') + (state === 'off' ? NOT_CONNECTED : pulls && state === 'missing' ? 'Latest work has none' : first.words)
}
