import { api } from './api'
import type { PullWatch } from './prWatch'
import { workspace as ws } from './workspace.svelte'

// The caller's own pull requests in the open project, by run, for the
// sprint cards and the run page. One read per workspace change, at most
// one every few seconds, shared by every chip on screen.
const GAP = 5_000

class PullRequests {
  byRun = $state.raw<Record<string, PullWatch>>({})
  /** Why a run's draft PR is not on GitHub yet, in one short line. */
  notes = $state.raw<Record<string, string>>({})
  private project?: string
  private last = 0
  private request?: AbortController
  private trailing?: ReturnType<typeof setTimeout>

  refresh() {
    const project = ws.project?.id
    if (!project || ws.stale) return
    if (project !== this.project) {
      this.project = project
      this.byRun = {}
      this.notes = {}
      this.last = 0
    }
    const wait = this.last + GAP - Date.now()
    if (wait > 0) {
      this.trailing ??= setTimeout(() => { this.trailing = undefined; this.refresh() }, wait)
      return
    }
    this.last = Date.now()
    this.request?.abort()
    const request = this.request = new AbortController()
    api<{ pull_requests: Record<string, PullWatch>; notes: Record<string, string> }>('/projects/' + project + '/pull-requests', undefined, request.signal)
      .then(result => {
        if (request.signal.aborted || this.project !== project) return
        this.byRun = result.pull_requests
        this.notes = result.notes
      })
      .catch(() => {})
  }

  /** Show a merge change at once, before the next read. */
  setMerge(runId: string, merge: PullWatch['merge']) {
    const watch = this.byRun[runId]
    if (watch) this.byRun = { ...this.byRun, [runId]: { ...watch, merge } }
  }
}

export const pullRequests = new PullRequests()
