<script lang="ts">
  import { api, message, type Escalation } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { rewriteDraft } from './drafts'
  import { Button } from './lib/ui'

  // The operator decides every time. No choice is pre-selected and nothing
  // happens on its own; the work waits without a model turn.
  let { run, escalation }: { run: string; escalation: Escalation } = $props()
  let busy = $state('')
  let error = $state('')

  async function answer(choice: 'go' | 'stop' | 'rewrite') {
    if (busy) return
    busy = choice
    error = ''
    try {
      const reply = await api<{ feature_id?: string; round?: number; objections?: string; sprint?: number | null }>(
        '/runs/' + run + '/escalation', { choice, round: escalation.round }, AbortSignal.timeout(15000))
      if (choice === 'rewrite' && reply.feature_id) rewriteDraft(reply.feature_id, escalation.round, reply.objections ?? '', reply.sprint)
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = ''
    }
  }
</script>

<div class="escalation" role="group" aria-label={'Round ' + escalation.round + ' of review'}>
  <Button disabled={!!busy} onclick={() => answer('go')}>{busy === 'go' ? 'Continuing…' : 'Keep going'}</Button>
  <Button disabled={!!busy} onclick={() => answer('stop')}>{busy === 'stop' ? 'Stopping…' : 'Stop here'}</Button>
  {#if escalation.rewrite}
    <Button disabled={!!busy} title="Cancels this sprint and opens PLN on the feature with REV's objections"
      onclick={() => answer('rewrite')}>{busy === 'rewrite' ? 'Cancelling…' : 'Cancel and rewrite the spec'}</Button>
  {/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
</div>

<style>
  .escalation { display: flex; flex-wrap: wrap; gap: 8px; margin: 6px 0; position: relative; z-index: 1 }
  .alert { flex-basis: 100% }
</style>
