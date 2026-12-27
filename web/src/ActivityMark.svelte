<script lang="ts">
  import CirclePause from '@lucide/svelte/icons/circle-pause'
  import PackageCheck from '@lucide/svelte/icons/package-check'
  import { Status } from './lib/ui'
  import type { State } from './activitySignals'

  let { state, label, dense = false }: { state: State; label: string; dense?: boolean } = $props()
</script>

{#if state === 'result' || state === 'paused'}
  <span class="mark" data-status={state} role="img" aria-label={label} title={label}>
    {#if state === 'result'}<PackageCheck size={dense ? 15 : 17}/>{:else}<CirclePause size={dense ? 15 : 17}/>{/if}
  </span>
{:else}
  <Status state={state === 'needs' ? 'you' : state === 'queued' ? 'waiting' : 'working'}
    {label} size={dense ? 'dense' : 'row'} embedded/>
{/if}

<style>
  .mark { display: inline-flex; flex: none; margin-left: auto; color: var(--ok) }
  [data-status=paused] { color: var(--purple-text) }
</style>
