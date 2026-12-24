<script lang="ts">
  import { api, message, type Thread } from './api'
  import { counted } from './attach.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { StatusIcon } from './lib/ui'

  // In place of the message box when a chat is closed. Its files are gone for good; writing on is one click away.
  let { chat }: { chat: Thread } = $props()
  let busy = $state(false)
  let error = $state('')
  let gone = $derived(counted(chat.pictures, chat.files))
  async function reopen() {
    busy = true
    error = ''
    try {
      await api('/conversations/' + chat.id + '/reopen', {})
      await ws.refresh()
    } catch (e) { error = message(e) } finally { busy = false }
  }
</script>

{#if error}<p class="alert" role="alert">{error}</p>{/if}
<div class="closed" role="status">
  <span class="st st--14 st--settled"><StatusIcon name="check"/></span>
  <span>Chat closed{gone ? ' · ' + gone + ' deleted' : ''}</span>
  <button class="link" disabled={busy || ws.stale} onclick={reopen}>Open again</button>
</div>

<style>
  .closed { display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 9px; min-height: 52px; padding: 6px 14px; border: 1px dashed var(--line-2); border-radius: 14px; font-size: 13px; color: var(--dim) }
  .alert { margin-bottom: 6px }
</style>
