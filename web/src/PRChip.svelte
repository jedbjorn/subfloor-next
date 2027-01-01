<script lang="ts">
  import { Status } from './lib/ui'
  import { workspace as ws } from './workspace.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import { chip } from './prWatch'

  // The pull request the server opened for this run and its checks, in a
  // few characters: "PR #7 · Not reviewed · CI 3/5". Nothing when there is
  // none, or one line when the server could not send it yet.
  let { runId }: { runId: string } = $props()
  $effect(() => {
    ws.here('github', 'queue')
    pullRequests.refresh()
  })
  let watch = $derived(pullRequests.byRun[runId])
  let line = $derived(watch && chip(watch))
  let words = $derived(watch && line && (watch.state === 'open' && !watch.reviewed ? 'Not reviewed · ' : '') + line.label)
  let note = $derived(pullRequests.notes[runId])
</script>

{#if watch && line}
  <small class="pr-chip row" title={'Pull request #' + watch.number + ' · ' + words}>
    {#if line.state}<Status state={line.state} label={line.label} size="dense" embedded live={false} decorative/>{/if}
    <span>PR #{watch.number} · {words}</span>
  </small>
{/if}
{#if note}<small class="pr-chip row"><span>{note}</span></small>{/if}

<style>
  .pr-chip { gap: 5px; align-items: center; min-width: 0 }
</style>
