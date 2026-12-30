<script lang="ts">
  import { api, message, type LimitPause } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'
  import { providers, type Lead, type Provider } from './models.svelte'
  import { modelName } from './nextModel'
  import Dialog from './Dialog.svelte'
  import ModelPick from './ModelPick.svelte'

  // Work paused at a usage limit. Nothing failed: what it did is kept, no
  // model turn is held and it goes on by itself. An offered fallback
  // takes one click. The manual picker stays available after Close.
  let { run, pause, offer, compact = false, turn = false }: {
    run: string
    pause: Pick<LimitPause, 'reset_at' | 'choice'> & { seat: LimitPause['seat'] | 'ADM' | 'OPS' }
    offer?: { from: Provider; lead: Lead }
    compact?: boolean
    turn?: boolean
  } = $props()
  let open = $state(false)
  let provider = $state<'claude' | 'codex' | 'opencode'>('codex')
  let model = $state('')
  let effort = $state('')
  let busy = $state('')
  let error = $state('')
  let waiting = $derived(pause.choice === 'wait')
  let size = $derived<'sm' | 'md'>(compact ? 'sm' : 'md')

  async function answer(choice: 'continue' | 'wait' | 'cancel') {
    if (busy) return
    busy = choice
    error = ''
    try {
      if (choice === 'cancel') await api('/runs/' + run + '/cancel', {}, AbortSignal.timeout(15000))
      else await api('/runs/' + run + '/limit',
        choice === 'continue' ? { choice, pick: offer?.lead ?? { provider, model, effort } } : { choice },
        AbortSignal.timeout(15000))
      open = false
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = ''
    }
  }
</script>

<div class="limit" role="group" aria-label="Usage limit">
  {#if offer}
    <span>Limit reached for {providers[offer.from]} · chat switched to {modelName(offer.lead)}</span>
    <Button {size} variant="primary" disabled={!!busy} onclick={() => answer('continue')}>Continue</Button>
    <Button {size} disabled={!!busy} onclick={() => answer('wait')}>Close</Button>
  {:else}
    <Button {size} disabled={!!busy} onclick={() => { error = ''; open = true }}>Continue…</Button>
    {#if turn}
      <Button {size} disabled={!!busy} onclick={() => answer('cancel')}>{busy === 'cancel' ? 'Stopping…' : 'Stop waiting'}</Button>
    {:else}
      <Button {size} disabled={!!busy || waiting} onclick={() => answer('wait')}>
        {waiting ? 'Waiting' : busy === 'wait' ? 'Saving…' : pause.reset_at ? 'Wait for the reset' : 'Let it wait'}</Button>
    {/if}
  {/if}
  {#if error && !open}<p class="alert small" role="alert">{error}</p>{/if}
</div>

{#if open}
  <Dialog title={'Continue ' + (pause.seat === 'OPS' ? 'DevOps' : pause.seat) + ' on another model'} close={() => { if (!busy) open = false }}>
    <div class="body">
      <p class="small dim">It picks up where it stopped. The work on disk is kept.</p>
      <ModelPick bind:provider bind:model bind:effort label="Continue with"/>
    </div>
    {#snippet footer()}
      {#if error}<p class="alert small" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button disabled={!!busy} onclick={() => { open = false }}>Cancel</Button>
        <Button variant="primary" disabled={!!busy || !model} onclick={() => answer('continue')}>
          {busy === 'continue' ? 'Continuing…' : 'Continue with this model'}</Button>
      </div>
    {/snippet}
  </Dialog>
{/if}

<style>
  .limit { display: flex; flex-wrap: wrap; gap: 8px; margin: 6px 0; align-items: center; position: relative; z-index: 1 }
  .limit span { overflow-wrap: anywhere }
  .limit .alert { flex-basis: 100% }
  .body { display: grid; gap: 12px }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  p.alert { padding: 6px 18px 0 }
  .limit p.alert { padding: 0 }
</style>
