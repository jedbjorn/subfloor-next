<script lang="ts">
  import { untrack } from 'svelte'
  import X from '@lucide/svelte/icons/x'
  import { api } from './api'
  import { unsent } from './unsent'
  import { workspace as ws } from './workspace.svelte'
  import { Status } from './lib/ui'

  // On every page: how the last update of this server ended, until the owner
  // closes it. After an update every page also loads the new version, at the
  // first moment that loses nothing unsent.
  let loaded = ''
  let closing = $state(false)
  $effect(() => {
    if (!ws.receivedAt || !ws.data) return
    const { build } = ws.data
    loaded ||= build
    if (build !== loaded && !untrack(unsent)) location.reload()
  })

  async function close() {
    if (closing) return
    closing = true
    try {
      await api('/server-update', { action: 'close' }, AbortSignal.timeout(15000))
      await ws.refresh()
    } catch { /* It stays, to close again. */ } finally { closing = false }
  }
</script>

{#if ws.data?.update_result}
  {const { ok, message } = $derived(ws.data.update_result)}
  <div class="sync-notice row small" role="status" aria-label="Server update">
    <Status state={ok ? 'done' : 'failed'} label={message} written/>
    <button class="icon" aria-label="Close" title="Close" disabled={closing || ws.stale} onclick={close}><X size={16}/></button>
  </div>
{/if}
