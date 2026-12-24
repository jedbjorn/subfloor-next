<script lang="ts">
  import { untrack } from 'svelte'
  import { devSetup } from './devSetup.svelte'
  import { featureLabel } from './references'
  import Dialog from './Dialog.svelte'
  import DeliveryFields, { initialReview } from './DeliveryFields.svelte'
  import { configured, models, type Selection } from './models.svelte'
  import NextLead from './NextLead.svelte'
  import { workspace as ws, type BuildReview } from './workspace.svelte'
  import { Button } from './lib/ui'

  let { selection, current, linked, mixed, apply, close }: {
    selection: Selection; current?: BuildReview; linked: boolean; mixed: boolean
    apply: (choice?: BuildReview) => void; close: () => void
  } = $props()
  const project = untrack(() => ws.project!)
  const feature = ws.plan.features.find(f => f.id === (ws.thread ? ws.runs.at(-1)?.feature_id : ws.route.context))
  const previous = untrack(() => current)
  const initial = initialReview(false)
  if (previous) {
    const { workload, provider, model, effort } = previous.reviewer
    initial.reviewer = { workload, provider, model, effort }
    initial.repairs = previous.repairs
    initial.review = true
    initial.drive = previous.live_drive
    initial.yolo = !!previous.yolo
  } else {
    initial.reviewer.workload = untrack(() => selection.workload)
  }
  let choice = $state(untrack(() => devSetup.paused?.review ?? initial))
  if (devSetup.paused?.review) devSetup.origin = undefined
  let changed = $derived(project.environment_revision !== ws.project!.environment_revision ||
    project.machine_id !== ws.project!.machine_id || (linked && project.plan_revision !== ws.project!.plan_revision))

  function save() {
    if (choice.editingRev || ws.stale || changed) return
    apply(choice.review ? {
      reviewer: models.request('REV', choice.reviewer), repairs: choice.repairs, live_drive: choice.drive,
      yolo: choice.yolo || undefined,
    } : undefined)
  }
</script>

<Dialog title="Review this build" {close}>
  <div class="fields">
    {#if linked}<h3>{featureLabel(feature)}</h3>{/if}
    <DeliveryFields {project} pause={() => ({review: { ...choice, editingRev: false }})} bind:choice {mixed}>
      {#snippet development()}
        <h3>DEV · Separate worktree</h3>
        {const lead = $derived(models.resolve('DEV', selection))}
        <p class="small dim">{#if lead.issue}{lead.label}{:else}<NextLead request={models.request('DEV', selection)} configured={configured(selection)}/>{/if}</p>
      {/snippet}
    </DeliveryFields>
    {#if changed}<p class="warn small">The project changed. Reopen this dialog to check the current settings.</p>{/if}
    {#if ws.stale}<p class="warn small">{ws.syncMessage}</p>{/if}
  </div>
  {#snippet footer()}
    <div class="actions">
      {#if current}<button class="link" aria-label="Remove review" onclick={() => apply()}>Remove review</button>{/if}
      <Button onclick={close}>Cancel</Button>
      <Button variant="primary" aria-label="Apply options" onclick={save} disabled={choice.editingRev || changed || ws.stale}>
        Apply<span class="more">options</span>
      </Button>
    </div>
  {/snippet}
</Dialog>

<style>
  .fields { overflow-wrap: anywhere }
  h3 { font-size: 13px }
  .link { margin-right: auto }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  .actions :global(.primary) { gap: 4px }
  @media (max-width: 380px) {
    .fields { gap: 10px }
    .fields :global(.limits) { padding-top: 6px }
    .fields :global(.options), .fields :global(.column) { gap: 8px }
    .actions { padding: 10px 12px; gap: 6px }
    .actions :global(.btn) { padding-inline: 8px }
    .more { display: none }
  }
</style>
