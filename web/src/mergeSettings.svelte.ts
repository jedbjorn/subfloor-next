import { api } from './api'

// Whether the open project has GitHub connected, and whether a merge moves
// the server checkout or deploys to production, or work opens its draft PR
// before review. Read once per project for the launch form and the chat
// sprint preview.
class MergeSettings {
  github = $state(false)
  follow_checkout = $state(true)
  draft_prs = $state(true)
  merge_deploys = $state(false)
  can_edit = $state(false)
  private project?: string

  load(project: string, force = false) {
    if (project === this.project && !force) return
    // Reading the same project again keeps what is shown until the answer.
    if (project !== this.project) this.github = false
    this.project = project
    api<{ github: boolean; follow_checkout: boolean; draft_prs: boolean; merge_deploys: boolean; can_edit: boolean }>('/projects/' + project + '/merge-settings')
      .then(s => { if (this.project === project) Object.assign(this, s) })
      .catch(() => {})
  }
}

export const mergeSettings = new MergeSettings()
