<script lang="ts">
  import Telescope from '@lucide/svelte/icons/telescope'
  import { counts, leadLabel, researchMessage, researchTitle, researchLabel, type ResearchReceipt } from './research'
  import RunStatus from './RunStatus.svelte'
  import ResearchReport from './ResearchReport.svelte'

  let { receipt }: { receipt: ResearchReceipt } = $props()
  let open = $state(false)
  let note = $derived(receipt.status === 'failed' ? researchMessage(receipt) : '')
</script>

<div class="receipt small" role="group" aria-label={'Research #' + receipt.number}>
  <div class="row head">
    <Telescope size={14} class="accent"/>
    <strong class="grow">{researchTitle(receipt)}</strong>
    <RunStatus status={receipt.status} label={researchLabel(receipt)}/>
  </div>
  <div class="row wrap dim facts">
    <span>{counts(receipt.searches, receipt.fetches)}</span>
    {#if receipt.wait_until && receipt.status === 'queued'}<span>Paused · usage limit</span>{:else if receipt.restarts}<span>Restarted</span>{/if}
    {#if receipt.lead}<span>{leadLabel(receipt.lead)}</span>{/if}
    <button class="link" onclick={() => open = true}>{receipt.status === 'complete' ? 'Open report' : 'Open'}</button>
  </div>
  {#if note}<p class="warn">{note}</p>{/if}
</div>
{#if open}<ResearchReport id={receipt.id} close={() => open = false}/>{/if}

<style>
  .receipt { padding: 9px 12px; background: var(--canvas); border: 1px solid var(--line); border-radius: 8px; overflow-wrap: anywhere }
  .head { gap: 8px; align-items: flex-start }
  .head :global(svg) { flex: none; margin-top: 2px }
  strong { color: var(--soft); font-size: 12.5px }
  .facts { gap: 2px 12px; margin: 3px 0 0 22px; font-variant-numeric: tabular-nums }
  .facts .link { margin-left: auto; min-height: 28px }
  p { margin: 4px 0 0 22px }
</style>
