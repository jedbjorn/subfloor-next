<script lang="ts">
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Stop } from './lib/ui'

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

<Stop stopping={busy || run.progress === 'Stopping…'} disabled={ws.stale} onclick={stop}/>
{#if error}<small class="bad" role="alert">{error}</small>{/if}
