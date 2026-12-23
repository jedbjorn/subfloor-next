import { models } from './models.svelte'
import { helperChoices, matchesGrant } from './mixed'
import { needsSetup } from './deliveryDefaults'
import { starterCard } from './starters'
import { workspace as ws, type Assignment, type Draft } from './workspace.svelte'

// Resolve exactly what Send will use, independent of message edits. Each
// explicit change shadows only the corresponding part of the preset.
export function chatAssignment(draft: Draft) {
  const project = ws.project!
  const build = draft.kind === 'build'
  const { workload } = draft.selection
  const expected = build && workload !== 'question' ? ws.data!.delivery_defaults![workload] : null
  const latest = ws.runs.at(-1)
  const card = starterCard(ws.role, project.role === 'admin', draft.starter)
  const linked = ws.thread ? latest?.feature_id : ws.route.context
  const selection = models.request(ws.role, draft.selection)
  const role = draft.review?.reviewer
  const reviewer = role ? { workload: role.workload, provider: role.provider, model: role.model, effort: role.effort } : { workload }
  const review = !build || draft.review === null ? undefined : draft.review
    ? { ...draft.review, reviewer: models.request('REV', reviewer) }
    : expected?.review ? { reviewer: models.request('REV', reviewer), repairs: expected.repairs,
      live_drive: expected.live_drive } : undefined
  const saved = build && draft.helpers === undefined && expected?.helpers.length ? expected.helpers : []
  const eligible = saved.length ? helperChoices() : []
  const choices = saved.flatMap(slot => eligible.filter(option => option.workload === slot))
  const mixed = !build ? undefined : draft.helpers === undefined
    ? saved.length ? { lead: selection.expected, choices } : undefined : draft.helpers ?? undefined
  const incompatible = !!mixed && (selection.expected.provider !== 'codex' ||
    !!selection.expected_fallback && !selection.expected_fallback.standard)
  const helpersChanged = !!mixed && (incompatible || choices.length !== saved.length ||
    !!draft.helpers && !matchesGrant(draft.helpers, selection.expected))
  const custom = build && (draft.review !== undefined || draft.helpers !== undefined || draft.wake)
  const fields: Omit<Assignment, 'prompt'> = {
    kind: draft.kind, role: ws.role, conversation_id: ws.thread?.id ?? null,
    feature_id: !ws.thread ? ws.route.context : undefined,
    starter: !ws.thread && !build && card?.opening ? card.key : undefined,
    selection, wake_on_jobs: build && !review && !mixed && selection.expected.provider === 'codex' && draft.wake,
    mixed_helpers: mixed?.choices, reviewer: review?.reviewer, live_drive: review?.live_drive, repairs: review?.repairs,
    yolo: review && 'yolo' in review && review.yolo ? true : undefined,
    expected_environment_revision: build ? project.environment_revision : undefined,
    expected_plan_revision: build && linked ? project.plan_revision : undefined,
    launch: ws.launch(expected, custom, ws.thread ? latest?.id : undefined),
  }
  return { fields, review, mixed, custom, helpersChanged,
    blocked: review && needsSetup(project, review.live_drive),
    snapshot: JSON.stringify([fields, build && project.machine_id, linked]) }
}
