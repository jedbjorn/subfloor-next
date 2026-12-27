<script lang="ts">
  import { api, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'

  // Review also reaches older assignments outside the 50 on the board.
  let { board, moved }: { board: NonNullable<Run['board']>; moved?: () => void } = $props()
  let busy = $state(false)
  let error = $state('')

  async function file() {
    if (busy || ws.stale || !board.token) return
    busy = true
    error = ''
    try {
      await api('/runs/' + board.root + '/history', { history: !board.history, token: board.token }, AbortSignal.timeout(15_000))
      await ws.refresh()
      moved?.()
    } catch (e) {
      error = message(e)
      await ws.refresh()
    } finally {
      busy = false
    }
  }
</script>

{#if board.token}
  <button class="link" disabled={busy || ws.stale} onclick={file}>
    {board.history ? 'Restore to Needs attention' : 'Move to history'}
  </button>
  {#if error}<small class="bad" role="alert">{error}</small>{/if}
{/if}

<style>
  .link { min-height: 28px; text-align: left; white-space: normal }
  @media (max-width: 600px) { .link { min-height: 36px } }
</style>
