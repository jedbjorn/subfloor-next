<script lang="ts">
  import { untrack } from 'svelte'
  import Play from '@lucide/svelte/icons/play'
  import Dialog from './Dialog.svelte'
  import { active, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import DeliveryFields, { initialReview } from './DeliveryFields.svelte'
  import { activeDocument } from './planning'
  import { featureLabel, specLabel } from './references'
  import RetrySubmission from './RetrySubmission.svelte'
  import type { SprintDraft } from './devSetup.svelte'
  import { needsSetup, repairLimit } from './deliveryDefaults'
  import { models, type Selection } from './models.svelte'
  import { Button, Checkbox, Field } from './lib/ui'
  import { mergeSettings } from './mergeSettings.svelte'

  let { close, conversation, initialScope = '', initialCriteria, featureId, initialLead, submitted, fromPlan = false, initialDrive, initialReviewer, initialPlanner, resume }: {
    initialReviewer?: Selection; initialPlanner?: Selection; resume?: SprintDraft
    close: () => void; conversation?: string; initialScope?: string; submitted?: () => void
    initialCriteria?: string; featureId?: string | null; initialLead?: Selection; fromPlan?: boolean; initialDrive?: boolean
  } = $props()
  // Keep the preview and the submitted revisions together across live refreshes.
  const project = untrack(() => ws.project!)
  const linked = untrack(() => featureId ?? null)
  const key = untrack(() => [ws.data!.user, project.id, ws.data!.delivery_defaults!.grant, 'sprint', conversation, linked].join('/'))
  const feature = ws.plan.features.find(f => f.id === linked)
  const specs = ws.plan.docs.filter(d => linked && d.feature_id === linked && d.kind === 'spec' && activeDocument(d))
  const hasCheck = !!project.verify.trim()
  const previous = untrack(() => conversation ? ws.runs.at(-1)?.id : undefined)
  const originalScope = untrack(() => initialScope)
  const saved = untrack(() => ws.data!.delivery_defaults!.sprint)
  const initial = initialReview(!!saved || hasCheck)
  initial.maxUnits = saved?.max_units ?? 1
  initial.repairs = saved?.repairs ?? 1
  initial.drive = untrack(() => initialDrive) ?? saved?.live_drive ?? false
  initial.reviewer = untrack(() => initialReviewer) ?? initial.reviewer
  initial.planner = untrack(() => initialPlanner) ?? initial.planner
  let scope = $state(untrack(() => resume?.scope ?? originalScope))
  let criteria = $state(untrack(() => resume?.criteria ?? initialCriteria ?? feature?.criteria ?? ''))
  let selection = $state<Selection>(untrack(() => resume?.selection ?? initialLead ?? { workload: 'big' }))
  let choice = $state(untrack(() => resume?.choice ?? initial))
  let editingDev = $state(false)
  let wake = $state(untrack(() => resume?.wake ?? false))
  // Merge approved units: the operator's grant for this sprint's PRs, on by default.
  let merge = $state(true)
  $effect(() => { mergeSettings.load(project.id) })
  function settings() {
    const { user, timeout_seconds, delivery_defaults, model, effort, presets } = ws.data!
    // Enrollment alone leaves the reviewed models and fallback policy intact.
    const choices = presets.filter(p => p.role !== 'ADM').map(({ follow_latest, ...choice }) => choice)
    return JSON.stringify([user, delivery_defaults!.grant, delivery_defaults!.sprint, timeout_seconds,
      model, effort, choices, ws.project!.environment_revision,
      linked && ws.project!.plan_revision, conversation && ws.runs.at(-1)?.id])
  }
  let pending = $derived(ws.pending[key])
  let snapshot = $state(untrack(() => resume?.snapshot ?? settings()))
  let changed = $derived(!pending && snapshot !== settings())
  function pause() {
    return { sprint: { scope, criteria, selection, wake, choice: { ...choice, editingRev: false, editingPln: false },
      conversation, featureId, fromPlan, snapshot, submitted } }
  }
  let lead = $derived(models.resolve('DEV', selection))
  let canWake = $derived(lead.provider === 'codex')
  let singleUnit = $derived(lead.provider === 'opencode')
  let busy = $state(false)
  let error = $state('')
  let issue = $derived.by(() => {
    if (ws.stale) return ws.syncMessage
    if (pending) return
    if (project.id !== ws.project!.id || ws.project!.mode === 'solo') return 'Reopen this sprint in a Team project.'
    if (project.environment_revision !== ws.project!.environment_revision || project.machine_id !== ws.project!.machine_id)
      return 'The dev target changed. Reopen this sprint to confirm the check.'
    if (ws.project!.dev_paused) return project.dev + ' is paused for maintenance. New sprints cannot start here until it resumes.'
    if (linked && (!feature || project.plan_revision !== ws.project!.plan_revision))
      return 'Project planning changed. Reopen this sprint to check the linked requirements.'
    if (conversation && (previous !== ws.runs.at(-1)?.id || active(ws.runs.at(-1)?.status)))
      return 'This chat has a newer turn. Review it before starting a sprint.'
    if (changed) return 'Sprint settings changed. Check the current choices.'
    if (choice.review && needsSetup(project, choice.drive)) return 'Finish dev setup or change this sprint.'
    if (editingDev || choice.editingRev || choice.editingPln) return 'Apply or cancel the model edit before starting.'
    if (lead.issue) return lead.issue
    if (singleUnit && choice.maxUnits > 1) return 'OpenCode requires a single unit. Choose Single unit or another DEV lead.'
    if (choice.review && specs.length > 8) return 'Review supports up to 8 active specs. Update the linked specs before starting.'
    if (new TextEncoder().encode(prompt).length > 32768) return 'Shorten the scope and acceptance criteria to 32 KiB combined.'
  })
  let prompt = $derived(scope.trim() + '\n\nAcceptance criteria\n' + criteria.trim())
  let disabled = $derived(!scope.trim() || !criteria.trim() || busy || !!issue)
  function dismiss() { if (!busy) close() }
  function finish() {
    if (initialScope === originalScope) submitted?.()
    close()
  }
  $effect(() => {
    const request = pending
    if (!busy && request && ws.receipt(request)) {
      delete ws.pending[key]
      error = ''
      if (prompt === request.prompt) finish()
    }
  })
  async function start() {
    if (disabled) return
    busy = true
    error = ''
    try {
      await ws.send(key, pending ?? {
        launch: ws.launch(ws.data!.delivery_defaults!.sprint, true, previous),
        prompt, kind: 'sprint', role: 'DEV', conversation_id: conversation ?? null,
        selection: models.request('DEV', selection), feature_id: linked, wake_on_jobs: !choice.review && canWake && wake,
        reviewer: choice.review ? models.request('REV', choice.reviewer) : undefined,
        planner: choice.review && choice.plan ? models.request('PLN', choice.planner) : undefined,
        max_units: choice.review && choice.plan && choice.maxUnits > 1 ? choice.maxUnits : undefined,
        live_drive: choice.review && choice.drive,
        yolo: choice.review && choice.yolo ? true : undefined,
        repairs: choice.review ? repairLimit(choice.repairs, choice.drive) : undefined,
        merge_approved: choice.review && mergeSettings.github && merge ? true : undefined,
        expected_environment_revision: project.environment_revision,
        expected_plan_revision: linked ? project.plan_revision : undefined,
      })
      finish()
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

<div class="launch">
<Dialog title="Start sprint" close={dismiss}>
  <form class="fields" onsubmit={e => { e.preventDefault(); if (!pending) void start() }} inert={busy}>
    <DeliveryFields {project} {pause} bind:choice {canWake} {singleUnit} bind:wake>
      {#snippet assignment()}
        {#if fromPlan}
          <p class="dim small">Only this edited scope goes to the new DEV chat.</p>
        {/if}
        {#if feature && !pending}
          <details class="small">
            <summary>Linked scope · {featureLabel(feature)} · {specs.length} {specs.length === 1 ? 'spec' : 'specs'}</summary>
            <p>{feature.summary}</p>
            {#if feature.criteria}<p>Saved criteria · {feature.criteria}</p>{/if}
            {#each specs as spec}<p>{specLabel(spec)}</p>{/each}
          </details>
        {/if}
        <Field dense label="Scope">
          <textarea data-focus required rows="3" placeholder="What should change?" bind:value={scope}></textarea>
        </Field>
        <Field dense label="Acceptance criteria">
          <textarea required rows="2" placeholder="How will you know it works?" bind:value={criteria}></textarea>
        </Field>
      {/snippet}
      {#snippet development()}
        <h3>DEV · Separate worktree</h3>
        <ModelPicker role="DEV" bind:selection sprint bind:editing={editingDev} previous={conversation ? ws.runs.at(-1) : undefined}/>
      {/snippet}
    </DeliveryFields>
    {#if choice.review && mergeSettings.github}
      <Checkbox bind:checked={merge}>Merge approved units <span class="dim">· each approved PR merges when its checks pass</span></Checkbox>
    {/if}
    {#if pending && !busy}
      <RetrySubmission request={pending} {disabled} changed={prompt !== pending.prompt}
        retry={start} discard={() => { delete ws.pending[key]; error = '' }}/>
    {:else if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
    {#if changed && project.environment_revision === ws.project!.environment_revision && (!linked || project.plan_revision === ws.project!.plan_revision)}
      <button type="button" class="link" onclick={() => snapshot = settings()}>Use current settings</button>
    {/if}
    <div class="actions">
      <Button type="button" disabled={busy} onclick={dismiss}>Cancel</Button>
      <Button type="submit" variant="primary" disabled={disabled || !!pending}><Play size={14}/> {busy ? 'Starting…' : 'Start sprint'}</Button>
    </div>
  </form>
</Dialog>
</div>

<style>
  .launch { display: contents }
  .launch :global(dialog[aria-label="Start sprint"]) { width: min(940px,94vw) }
  .fields { gap: 12px; overflow-wrap: anywhere }
  textarea { min-height: 4.5em }
  h3 { font-size: 13px }
  summary { cursor: pointer; color: var(--accent) }
  details p { margin-top: 6px; white-space: pre-wrap }
  @media (max-width: 470px) { textarea { font-size: 16px } }
</style>
