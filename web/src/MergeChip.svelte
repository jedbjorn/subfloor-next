<script lang="ts">
  import { Status } from './lib/ui'
  import { pullRequests } from './pullRequests.svelte'
  import { mergeChip } from './merge'

  // The merge beside the PR chip: waiting, needs you on GitHub, merged.
  let { runId }: { runId: string } = $props()
  let line = $derived(mergeChip(pullRequests.byRun[runId]?.merge))
</script>

{#if line && line.label !== 'Merged'}
  <small class="merge-chip row" title={line.label}>
    {#if line.state}<Status state={line.state} label={line.label} size="dense" embedded live={false} decorative/>{/if}
    <span>{line.label}</span>
  </small>
{/if}

<style>
  .merge-chip { gap: 5px; align-items: center; min-width: 0 }
</style>
