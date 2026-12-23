<script lang="ts">
  import { Status } from './lib/ui'
  import { helperStates } from './statusMap'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import { workloads } from './models.svelte'
  import { helperLabel, fallbackLabel, type HelperReceipt } from './mixed'

  let { receipt, open = false }: { receipt: HelperReceipt; open?: boolean } = $props()
  let calls = $derived(receipt.calls)
  let last = $derived(calls.at(-1))
  let warnings = $derived(['held', 'cancelled', 'failed'].map(status => {
    const n = calls.filter(call => call.status === status).length
    return n ? n + ' ' + status : ''
  }).filter(Boolean).join(' · '))
  const phases = { lead: '', repair: 'Repair 1', repair2: 'Repair 2' }
  const labels = { running: 'Running', complete: 'Complete', failed: 'Failed', held: 'Held', cancelled: 'Cancelled' }
  function count(n: number | null) { return n == null ? 'Unknown' : n.toLocaleString() }
</script>

<details class="small" {open} ontoggle={e => {
  if (e.currentTarget.open && !open) e.currentTarget.scrollIntoView({ block: 'nearest' })
}}>
  <summary class="row wrap">
    <ChevronRight size={14}/>
    <strong>Mixed helpers</strong>
    <span>{calls.length === 1 ? "1 request" : `${calls.length} requests`}</span>
    {#if last?.status === 'running'}<Status state="working" label={workloads[last.workload] + ' running'} size="dense" live={false} written/>{/if}
    {#if warnings}<Status state="warning" label={warnings} size="dense" written/>{/if}
  </summary>
  <div class="info">
    {#each calls as call}
      <div>
        <div class="row wrap">
          <strong class="grow">{phases[call.phase]}{call.phase === 'lead' ? '' : ' · '}{workloads[call.workload]}</strong>
          <Status state={helperStates[call.status]} label={labels[call.status]} size="dense" live={false} written/>
        </div>
        <p>{helperLabel(call)}</p>
        {#if call.status !== 'running' && call.status !== 'held'}
          <p>Reported tokens · Input {count(call.input_tokens)} · Output {count(call.output_tokens)}</p>
        {/if}
        {#if call.reason}<p class={{ dim: call.status === 'complete' }}>{call.reason}</p>{/if}
      </div>
    {/each}
    <div>
      <strong>Allowed helpers</strong>
      {#each receipt.choices as choice}
        <p>{workloads[choice.workload]} · {helperLabel(choice.expected)}</p>
        {#if choice.expected_fallback}<p>{fallbackLabel(choice.expected_fallback)}</p>{/if}
      {/each}
    </div>
  </div>
</details>

<style>
  details { color: var(--dim); overflow-wrap: anywhere; font-variant-numeric: tabular-nums }
  summary { cursor: pointer; gap: 4px 8px; list-style: none }
  summary::-webkit-details-marker { display: none }
  summary:hover, strong { color: var(--soft) }
  details[open] :global(svg) { transform: rotate(90deg) }
  .info { margin-top: 7px; padding: 10px 12px; background: var(--canvas); border-radius: 8px }
  .info > div + div { border-top: 1px solid var(--line); margin-top: 8px; padding-top: 8px }
  p { margin-top: 2px }
</style>
