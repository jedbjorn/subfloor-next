<script lang="ts">
  import Square from '@lucide/svelte/icons/square'
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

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

<Button variant="danger" size="sm" disabled={busy || ws.stale || run.progress === 'Stopping…'} onclick={stop}>
  <Square size={11} fill="currentColor"/>{busy || run.progress === 'Stopping…' ? 'Stopping…' : 'Cancel'}
</Button>
{#if error}<small class="bad" role="alert">{error}</small>{/if}
