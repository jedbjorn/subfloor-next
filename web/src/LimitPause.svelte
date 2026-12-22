<script lang="ts">
  import { api, message, type LimitPause } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'
  import Dialog from './Dialog.svelte'
  import ModelPick from './ModelPick.svelte'

  // A step stopped at a usage limit. Nothing failed: the work on disk is
  // kept and no model turn is held. One line of actions: continue on a model
  // picked in a dialog, or wait for the reset.
  let { run, pause, compact = false }: { run: string; pause: LimitPause; compact?: boolean } = $props()
  let open = $state(false)
  let provider = $state<'claude' | 'codex' | 'opencode'>('codex')
  let model = $state('')
  let effort = $state('')
  let busy = $state('')
  let error = $state('')
  let waiting = $derived(pause.choice === 'wait')
  let size = $derived<'sm' | 'md'>(compact ? 'sm' : 'md')

  async function answer(choice: 'continue' | 'wait') {
    if (busy) return
    busy = choice
    error = ''
    try {
      await api('/runs/' + run + '/limit',
        choice === 'continue' ? { choice, pick: { provider, model, effort } } : { choice },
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
  <Button {size} disabled={!!busy} onclick={() => { error = ''; open = true }}>Continue…</Button>
  {#if pause.reset_at}
    <Button {size} disabled={!!busy || waiting} onclick={() => answer('wait')}>
      {waiting ? 'Waiting for the reset' : busy === 'wait' ? 'Saving…' : 'Wait for the reset'}</Button>
  {/if}
  {#if error && !open}<p class="alert small" role="alert">{error}</p>{/if}
</div>

{#if open}
  <Dialog title={'Continue ' + pause.seat + ' on another model'} close={() => { if (!busy) open = false }}>
    <div class="body">
      <p class="small dim">It picks up where it stopped. The work on disk is kept.</p>
      <ModelPick bind:provider bind:model bind:effort label="Continue with" opencode={pause.seat === 'DEV'}/>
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
  .limit .alert { flex-basis: 100% }
  .body { display: grid; gap: 12px }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  p.alert { padding: 6px 18px 0 }
  .limit p.alert { padding: 0 }
</style>
