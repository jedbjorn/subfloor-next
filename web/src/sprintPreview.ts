import { models, type Selection } from './models.svelte'
import { quality, sprintPin } from './deliveryDefaults'
import { sprintScope, type SprintCommand } from './sprintGo'
import { workspace as ws, type Assignment } from './workspace.svelte'
import type { Feature } from './planning'

// Gather the same checked lead requests as Start sprint. The server builds
// the prompt from the saved feature, never from chat text or chat history.
export function sprintPreview(command: SprintCommand, choice: Selection, detail?: Feature) {
  const project = ws.project!
  const expected = ws.data!.delivery_defaults!.sprint
  const policy = expected ?? quality
  const drive = command.explicitDrive ? command.drive : policy.live_drive
  const plan = detail ? { ...ws.plan, features: ws.plan.features.map(f =>
    f.id === detail.id && f.revision === detail.revision ? detail : f) } : ws.plan
  const scope = sprintScope({ ...command, drive }, plan, project)
  const { feature } = scope
  const pin = sprintPin(ws.role, choice, models.resolve(ws.role, choice).expected)
  const seat = (role: 'DEV' | 'PLN' | 'REV') => pin[role] ?? { workload: models.seat(role, 'big') }
  const planner = models.request('PLN', seat('PLN'))
  const selection = models.request('DEV', seat('DEV'))
  const reviewer = models.request('REV', seat('REV'))
  const presetIssue = models.resolve('DEV', seat('DEV')).issue ?? models.resolve('PLN', seat('PLN')).issue ??
    models.resolve('REV', seat('REV')).issue
  const issue = scope.issue ?? presetIssue
  const request: Assignment | undefined = feature && !issue ? {
    kind: 'sprint', role: 'DEV', conversation_id: null, prompt: '', feature_id: feature.id,
    lane: ws.role === 'DEV' ? ws.lane : undefined,
    planner_lane: ws.role === 'PLN' ? ws.lane : undefined,
    sprint_go: {
      number: feature.number, user: ws.data!.user,
      from_run: ws.thread ? ws.runs.at(-1)?.id : undefined,
    },
    launch: ws.launch(expected, drive !== policy.live_drive),
    selection, planner, reviewer, repairs: policy.repairs, live_drive: drive,
    max_units: policy.max_units, merge_approved: null,
    expected_environment_revision: project.environment_revision,
    expected_plan_revision: project.plan_revision,
  } : undefined
  const snapshot = JSON.stringify([project.id, feature?.revision, request, issue])
  const loading = !!feature && feature.criteria === undefined && !issue
  return { ...scope, pin, issue, presetIssue, request, snapshot, loading }
}
