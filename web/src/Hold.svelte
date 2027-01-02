<script lang="ts">
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'

  // Pause a sprint, or let it go on. A step that runs finishes first.
  let { run, stopped = false }: { run: Pick<Run, 'id' | 'on_hold'>; stopped?: boolean } = $props()
  const notice = $props.id()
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

<button class="link" disabled={busy || ws.stale} aria-describedby={notice}
  onclick={() => set(!stopped && !run.on_hold)}>{stopped || run.on_hold ? 'Resume work' : 'Pause work'}</button>
{#if !stopped}<small class="dim" id={notice}>A running step finishes first. Merges you allowed wait until you resume.</small>{/if}
{#if error}<small class="bad" role="alert">{error}</small>{/if}
