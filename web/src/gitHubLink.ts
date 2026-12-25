import type { Project } from './api'
import { workspace as ws } from './workspace.svelte'

/** Whether this person may connect the project from here, as Settings → GitHub does. */
export const canConnect = (project: Project | undefined) => !!ws.data?.can_maintain && project?.role === 'admin'

/** Go to where a project is connected. */
export function connect(project: string) {
  ws.navigate({ tab: 'Settings', settings: 'github', preset: undefined, ...(project !== ws.project?.id && {
    project, conversation: undefined, draft: undefined, context: undefined, stream: undefined }) })
}
