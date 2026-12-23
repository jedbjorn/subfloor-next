<script lang="ts">
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'

  // Pause a sprint, or let it go on. A step that runs finishes first.
  let { run }: { run: Pick<Run, 'id' | 'on_hold'> } = $props()
  let busy = $state(false)
  let error = $state('')
  async function set(paused: boolean) {
    if (busy || ws.stale) return
    busy = true
    error = ''
    try {
      await api('/runs/' + run.id + '/hold', { paused }, AbortSignal.timeout(15_000))
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<button class="link" disabled={busy || ws.stale} title={run.on_hold ? undefined : 'A running step finishes first'}
  onclick={() => set(!run.on_hold)}>{run.on_hold ? 'Resume' : 'Pause'}</button>
{#if error}<small class="bad" role="alert">{error}</small>{/if}
