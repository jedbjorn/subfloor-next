<script lang="ts">
  import { result } from './visibleResults'
  import Database from '@lucide/svelte/icons/database'
  import { memoryReceipt, recordLabel, recordNote, recordVerb, type RecordWrite } from './records'
  import { openDoc } from './planView'
  import { workspace as ws } from './workspace.svelte'

  import { reference } from './references'
  import DecisionActions from './DecisionActions.svelte'

  let { writes }: { writes: RecordWrite[] } = $props()
  let hasRecords = $derived(writes.some(write => write.kind !== 'decision' && write.kind !== 'preference'))
  let admin = $derived(ws.project?.role === 'admin')
  let specs = $derived(new Set(ws.plan.docs.filter(d => d.kind === 'spec').map(d => d.id)))

  function present(write: RecordWrite) {
    if (write.kind === 'flag') return ws.plan.flags.some(f => f.id === write.id)
    if (write.kind === 'feature') return ws.plan.features.some(f => f.id === write.id)
    if (write.kind === 'document') return ws.plan.docs.some(d => d.id === write.id)
    return true
  }

  function open(write: RecordWrite) {
    if (write.kind === 'document') openDoc(write.id)
    else if (write.kind === 'flag') ws.navigate({ tab: 'Flags', flag: write.id, stream: undefined })
    else if (write.kind === 'rule') ws.navigate({ tab: 'Decisions' })
    else ws.navigate({ tab: 'Roadmap', feature: write.id, stream: undefined })
  }
</script>

<div class={['small', { receipt: hasRecords }]} role="group" aria-label="Records changed">
  {#if hasRecords}
    <div class="row head"><Database size={14} class="accent"/><strong>Records changed</strong></div>
  {/if}
  <ul>
    {#each writes as write, i (i)}
      {const item = $derived(write.kind === 'decision' ? ws.data?.decisions.find(d => d.id === write.id) : undefined)}
      {const receipt = $derived(memoryReceipt(write, item))}
      <li {@attach result(write.result_id)}>
        {#if admin && item?.status === 'proposed' && !item.deferred}
          <div class="proposal" role="group" aria-label="Proposed decision">
            <span class="dim">{item.features.length ? item.features.map(f => reference(f, 'Feature')).join(', ') : 'Project'} · Proposed decision{item.later ? ' · Later' : ''}</span>
            <p>{item.body}</p>
            {#if item.replaces.length}<small class="dim">Replaces {item.replaces.map(d => reference(d, 'Decision')).join(', ')}</small>{/if}
            <DecisionActions {item} inline/>
          </div>
        {:else if admin && item?.status === 'proposed' && item.deferred}
          <button class="link" title="Review in Decisions" onclick={() => ws.navigate({ tab: 'Decisions', decision: write.id })}>{receipt}</button>
        {:else if receipt}
          <span class="dim">{receipt}</span>
        {:else}
          {const label = $derived(recordLabel(write, specs, write.id))}
          {const note = $derived(recordNote(write))}
          <span class="dim">{recordVerb(write)}</span>
          {#if present(write)}<button class="link" onclick={() => open(write)}>{label}</button>{:else}<span>{label}</span>{/if}
          {#if note}<span class="dim">· {note}</span>{/if}
        {/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  .receipt { padding: 9px 12px; background: var(--canvas); border: 1px solid var(--line); border-radius: 8px; overflow-wrap: anywhere }
  .head { gap: 8px; align-items: center }
  .head :global(svg) { flex: none }
  strong { color: var(--soft); font-size: 12.5px }
  .receipt ul { margin: 3px 0 0 22px }
  ul { margin: 0; padding: 0; list-style: none; display: grid; gap: 2px }
  li .link { min-height: 24px; white-space: normal; text-align: left; overflow-wrap: anywhere }
  .proposal { display: grid; gap: 5px; padding-block: 4px; overflow-wrap: anywhere }
  .proposal p { font-size: 14px; white-space: pre-wrap }
</style>
