<script lang="ts">
  import { untrack } from 'svelte'
  import { message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { mergeSettings } from './mergeSettings.svelte'
  import { Button } from './lib/ui'

  // Asked once per project, where work starts. It holds nothing up: until an
  // admin answers, sprints merge as after a No.
  let busy = $state(false)
  let error = $state('')
  // While it is asked, look whether someone answered it elsewhere.
  $effect(() => {
    ws.receivedAt
    mergeSettings.load(ws.project!.id, untrack(() => mergeSettings.asks))
  })

  async function answer(deploys: boolean) {
    if (busy) return
    busy = true
    error = ''
    try { await mergeSettings.save(ws.project!.id, { merge_deploys: deploys }) }
    catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

{#if mergeSettings.asks}
  <div class="ask row wrap small" role="group" aria-label="Merging">
    <span>Does merging to {mergeSettings.branch ?? 'the default branch'} deploy to a server? <span class="dim">Publishing a release or package does not count.</span></span>
    <span class="row">
      <Button size="sm" type="button" disabled={busy || ws.stale} onclick={() => answer(true)}>Yes</Button>
      <Button size="sm" type="button" disabled={busy || ws.stale} onclick={() => answer(false)}>No</Button>
    </span>
    {#if error}<span class="alert" role="alert">{error}</span>{/if}
  </div>
{/if}

<style>
  .ask { gap: 6px 12px; color: var(--ink); overflow-wrap: anywhere }
  .ask .row { gap: 6px }
</style>
