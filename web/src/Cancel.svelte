<script lang="ts">
  import Square from '@lucide/svelte/icons/square'
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'

  let { run }: { run: Pick<Run, 'id' | 'progress'> } = $props()
  let busy = $state(false)
  let error = $state('')
  async function stop() {
    if (busy || ws.stale) return
    busy = true
    error = ''
    try {
      await api('/runs/' + run.id + '/cancel', {}, AbortSignal.timeout(15_000))
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<button class="btn danger compact" disabled={busy || ws.stale || run.progress === 'Stopping…'} onclick={stop}>
  <Square size={11} fill="currentColor"/>{busy || run.progress === 'Stopping…' ? 'Stopping…' : 'Cancel'}
</button>
{#if error}<small class="bad" role="alert">{error}</small>{/if}
