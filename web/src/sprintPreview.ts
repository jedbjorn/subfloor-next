import { models, type Selection } from './models.svelte'
import { quality, repairLimit, sprintPin } from './deliveryDefaults'
import { sprintScope, type SprintCommand } from './sprintGo'
import { workspace as ws, type Assignment } from './workspace.svelte'

// Gather the same checked lead requests as Start sprint. The server builds
// the prompt from the saved feature, never from chat text or chat history.
export function sprintPreview(command: SprintCommand, choice: Selection) {
  const project = ws.project!
  const expected = ws.data!.delivery_defaults!.sprint
  const policy = expected ?? quality
  const drive = command.explicitDrive ? command.drive : policy.live_drive
  const scope = sprintScope({ ...command, drive }, ws.plan, project)
  const { feature } = scope
  const pin = sprintPin(ws.role, choice, models.resolve(ws.role, choice).expected)
  const planner = models.request('PLN', pin.PLN ?? { workload: 'big' })
  const selection = models.request('DEV', pin.DEV ?? { workload: 'big' })
  const reviewer = models.request('REV', pin.REV ?? { workload: 'big' })
  const presetIssue = models.issue('DEV', selection.expected.provider, selection.expected.model) ??
    (selection.expected.provider === 'opencode' && policy.max_units > 1 ? 'OpenCode requires one DEV unit.' : undefined)
  const issue = scope.issue ?? presetIssue
  const request: Assignment | undefined = feature && !issue ? {
    kind: 'sprint', role: 'DEV', conversation_id: null, prompt: '', feature_id: feature.id,
    sprint_go: {
      number: feature.number, user: ws.data!.user, timeout_seconds: ws.data!.timeout_seconds,
      from_run: ws.thread ? ws.runs.at(-1)?.id : undefined,
    },
    launch: ws.launch(expected, drive !== policy.live_drive),
    selection, planner, reviewer, repairs: repairLimit(policy.repairs, drive), live_drive: drive,
    max_units: policy.max_units, wake_on_jobs: false, merge_approved: true,
    expected_environment_revision: project.environment_revision,
    expected_plan_revision: project.plan_revision,
  } : undefined
  const snapshot = JSON.stringify([project.id, feature?.revision, request, issue])
  return { ...scope, pin, issue, presetIssue, request, snapshot }
}
