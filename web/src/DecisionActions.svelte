<script lang="ts">
  import Check from '@lucide/svelte/icons/check'
  import { api, message } from './api'
  import type { DecisionSubmission } from './records'
  import { workspace as ws } from './workspace.svelte'
  import Deferred from './Deferred.svelte'
  import { Button } from './lib/ui'

  // A submitted decision answered in place: one tap to accept, or undo one noted without asking.
  // `revise` starts a reply about it, where there is a composer.
  let { id, name, decision, revise, project = ws.project! }: {
    id: string
    /** Check in can show another project. */
    project?: { id: string; name: string }
    /** The decision's reference, for the buttons' names. */
    name: string
    decision: DecisionSubmission
    revise?: () => void
  } = $props()
  let reviewing = $state(false)
  let busy = $state(false)
  let error = $state('')
  async function act(what: 'accept' | 'dismiss' | 'undo') {
    busy = true
    error = ''
    try {
      await api('/decisions/' + id + '/' + what, {})
    } catch (e) { error = message(e) } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

{#if decision.waiting}
  <div class="row wrap decision-actions">
    {#if decision.review?.length}
      <Button size="sm" disabled={busy || ws.stale} aria-label={'Review ' + name} onclick={() => reviewing = true}>Review</Button>
    {:else}
      <Button size="sm" disabled={busy || ws.stale} aria-label={'Accept ' + name} onclick={() => act('accept')}><Check size={14}/> Accept</Button>
    {/if}
    {#if revise}<Button size="sm" variant="quiet" disabled={busy} aria-label={'Revise ' + name} onclick={revise}>Revise</Button>{/if}
    <Button size="sm" variant="quiet" disabled={busy || ws.stale} aria-label={'Dismiss ' + name} onclick={() => act('dismiss')}>Dismiss</Button>
  </div>
{:else if decision.can_undo}
  <button class="link undo" disabled={busy || ws.stale} aria-label={'Undo ' + name} onclick={() => act('undo')}>Undo</button>
{/if}
{#if error}<p class="alert small" role="alert">{error}</p>{/if}

{#if reviewing}
  <Deferred label="Review decisions" load={() => import('./DecisionReview.svelte')} close={() => reviewing = false}>
    {#snippet children(DecisionReview)}<DecisionReview {project} proposal={id} close={() => reviewing = false}/>{/snippet}
  </Deferred>
{/if}

<style>
  .decision-actions { gap: 6px; position: relative; z-index: 1 }
  @media (max-width: 600px) { .decision-actions :global(.btn) { min-height: 40px } }
</style>
