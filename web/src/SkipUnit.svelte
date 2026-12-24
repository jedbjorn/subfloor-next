<script lang="ts">
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'

  // Go on without a unit that is stuck, and without what builds on it.
  let { run, unit }: { run: string; unit: number } = $props()
  let busy = $state(false)
  let error = $state('')
  async function skip() {
    if (busy || ws.stale) return
    busy = true
    error = ''
    try {
      await api('/runs/' + run + '/skip', { unit }, AbortSignal.timeout(15_000))
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<button class="link" disabled={busy || ws.stale} title="Units that need it are left out too" onclick={skip}>Go on without it</button>
{#if error}<small class="bad" role="alert">{error}</small>{/if}

<style>
  .link { justify-self: start }
  @media (max-width: 600px) { .link { min-height: 36px } }
</style>
