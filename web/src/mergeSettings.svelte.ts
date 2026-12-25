import { api, type Source } from './api'

type Settings = {
  github: boolean; follow_checkout: boolean; draft_prs: boolean; draft_prs_source: Source; can_edit: boolean
  /** Whether merging deploys to a server. Null: nobody said yet. */
  merge_deploys: boolean | null
  /** A pull request here waits for the person's click: someone said that merging deploys. */
  merge_waits: boolean
  /** The default branch, while that is asked. */
  branch?: string | null
}

// Whether the open project has GitHub connected, and whether a merge moves
// the server checkout or deploys to a server, or work opens its draft PR
// before review. Read once per project for the launch form and the chat
// sprint preview, which read it again when they open.
class MergeSettings {
  github = $state(false)
  follow_checkout = $state(true)
  draft_prs = $state(true)
  draft_prs_source = $state<Source>('suggested')
  merge_deploys = $state<boolean | null>(null)
  merge_waits = $state(true)
  branch = $state<string | null>()
  can_edit = $state(false)
  private project?: string
  /** The person can settle whether merging deploys, and nobody has. */
  asks = $derived(this.github && this.can_edit && this.merge_deploys === null)

  load(project: string, force = false) {
    if (project === this.project && !force) return
    // Reading the same project again keeps what is shown until the answer.
    if (project !== this.project) this.github = false
    this.project = project
    api<Settings>('/projects/' + project + '/merge-settings')
      .then(s => { if (this.project === project) Object.assign(this, s) })
      .catch(() => {})
  }

  /** A null `draft_prs` goes back to the global default. */
  async save(project: string, change: Partial<Omit<Settings, 'draft_prs'>> & { draft_prs?: boolean | null }) {
    const saved = await api<Settings>('/projects/' + project + '/merge-settings', change)
    if (this.project === project) Object.assign(this, saved)
  }
}

export const mergeSettings = new MergeSettings()
