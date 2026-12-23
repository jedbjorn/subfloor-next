<script lang="ts">
  import type { Submission } from './workspace.svelte'
  import { describeLead, workloads, type LeadRequest } from './models.svelte'
  import { repairText, turnText } from './delivery'
  import { helperLabel, fallbackLabel } from './mixed'

  let { request, disabled, changed, retry, discard, original = request.prompt }: {
    request: Submission; disabled: boolean; changed: boolean; retry: () => void; discard: () => void
    original?: string
  } = $props()
</script>

{#snippet lead(selection: LeadRequest)}
  {workloads[selection.workload]} · {describeLead(selection.expected)}
  {#if selection.expected_fallback} · Fallback · {describeLead(selection.expected_fallback)}{/if}
{/snippet}

<div class="alert small" role="alert">
  <p>Delivery unconfirmed. Retry uses original settings. Discard won’t cancel queued work.</p>
  {#if request.labels.length}<strong>Original request · {request.labels.join(' · ')}</strong>{/if}
  <p>{request.kind} · {request.role} · {@render lead(request.selection)}
    {#if request.spec_review} · Spec review{/if}
    {#if request.stream_split} · Stream split{/if}
    {#if request.planner} · {request.kind === 'sprint' ? 'PLN planning and conclusion' : 'PLN conclusion'} · {@render lead(request.planner)}{/if}
    {#if request.reviewer} · Independent review with REV · {@render lead(request.reviewer)}
      {#if request.live_drive} · Live drive{/if}
      {#if request.max_units} · Up to {request.max_units} DEV units{/if}
      · {repairText(request.repairs ?? 1)} · {turnText(request.repairs ?? 1, !!request.planner && (request.kind === 'sprint' || 'concludes'), request.max_units)}
    {:else if request.kind === 'sprint'} · DEV only{/if}
    {#if request.wake_on_jobs} · Wake DEV when jobs finish{/if}
  </p>
  {#if request.mixed_helpers}
    <details>
      <summary>Mixed helpers across DEV and repairs</summary>
      {#each request.mixed_helpers as choice}
        <p>{workloads[choice.workload]} · {helperLabel(choice.expected)}</p>
        {#if choice.expected_fallback}<p>{fallbackLabel(choice.expected_fallback)}</p>{/if}
      {/each}
    </details>
  {/if}
  {#if changed}
    <details>
      <summary>Restore the original text to retry.</summary>
      <p>{original}</p>
    </details>
  {/if}
  <div class="row wrap">
    <button class="link" type="button" disabled={disabled || changed} onclick={retry}>Retry original request</button>
    <button class="link" type="button" onclick={discard}>Discard retry</button>
  </div>
</div>

<style>
  .alert {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 5px;
    margin-bottom: 6px;
    max-height: min(45dvh, 20em);
    white-space: normal;
  }
  details p { white-space: pre-wrap }
</style>
