<script lang="ts">
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  // Work held at the usage reserve. Only the person can let it go over, for this work alone.
  let { run }: { run: string } = $props()
  let busy = $state(false)
  let error = $state('')
  async function go() {
    busy = true
    error = ''
    try {
      await api('/runs/' + run + '/over-reserve', {})
    } catch (e) { error = message(e) } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<div class="over">
  <Button size="sm" disabled={busy || ws.stale} title="Applies to this work only" onclick={go}>
    {busy ? 'Continuing…' : `Go over ${ws.data?.reserve ?? 90}%`}</Button>
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
</div>

<style>
  .over { display: flex; flex-wrap: wrap; gap: 8px; margin: 6px 0; align-items: center }
</style>
