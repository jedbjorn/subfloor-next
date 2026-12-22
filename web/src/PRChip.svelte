<script lang="ts">
  import { Status } from './lib/ui'
  import { workspace as ws } from './workspace.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import { chip } from './prWatch'

  // The pull request the server opened for this run and its checks, in a
  // few characters: "PR #7 · CI 3/5". Nothing when there is none.
  let { runId }: { runId: string } = $props()
  $effect(() => {
    ws.receivedAt
    pullRequests.refresh()
  })
  let watch = $derived(pullRequests.byRun[runId])
  let line = $derived(watch && chip(watch))
</script>

{#if watch && line}
  <small class="pr-chip row" title={'Pull request #' + watch.number + ' · ' + line.label}>
    {#if line.state}<Status state={line.state} label={line.label} size="dense" embedded live={false} decorative/>{/if}
    <span>PR #{watch.number} · {line.label}</span>
  </small>
{/if}

<style>
  .pr-chip { gap: 5px; align-items: center; min-width: 0 }
</style>
