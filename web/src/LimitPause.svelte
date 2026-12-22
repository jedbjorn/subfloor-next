<script lang="ts">
  import { api, message, type LimitPause } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'
  import ModelPick from './ModelPick.svelte'

  // A step stopped at a usage limit. Nothing failed: the work on disk is
  // kept and no model turn is held. The operator continues on another model
  // or lets it wait for the reset.
  let { run, pause, compact = false }: { run: string; pause: LimitPause; compact?: boolean } = $props()
  let provider = $state<'claude' | 'codex'>('codex')
  let model = $state('')
  let effort = $state('')
  let busy = $state('')
  let error = $state('')
  let waiting = $derived(pause.choice === 'wait')

  async function answer(choice: 'continue' | 'wait') {
    if (busy) return
    busy = choice
    error = ''
    try {
      await api('/runs/' + run + '/limit',
        choice === 'continue' ? { choice, pick: { provider, model, effort } } : { choice },
        AbortSignal.timeout(15000))
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = ''
    }
  }
</script>

<div class="limit" role="group" aria-label="Usage limit">
  <ModelPick bind:provider bind:model bind:effort label="Continue with"/>
  <Button size={compact ? 'sm' : 'md'} disabled={!!busy || !model} onclick={() => answer('continue')}>
    {busy === 'continue' ? 'Continuing…' : 'Continue with this model'}</Button>
  {#if pause.reset_at}
    <Button size={compact ? 'sm' : 'md'} disabled={!!busy || waiting} onclick={() => answer('wait')}>
      {waiting ? 'Waiting for the reset' : busy === 'wait' ? 'Saving…' : 'Wait for the reset'}</Button>
  {/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
</div>

<style>
  .limit { display: flex; flex-wrap: wrap; gap: 8px; margin: 6px 0; align-items: center; position: relative; z-index: 1 }
  .limit :global(.pick) { flex-basis: 100% }
  .alert { flex-basis: 100% }
</style>
