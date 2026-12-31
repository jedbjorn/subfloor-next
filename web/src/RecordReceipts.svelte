<script lang="ts">
  import { result } from './visibleResults'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import Database from '@lucide/svelte/icons/database'
  import { SvelteSet } from 'svelte/reactivity'
  import { memoryReceipt, recordLabel, recordNote, recordVerb, type RecordWrite } from './records'
  import { openDoc } from './planView'
  import { workspace as ws } from './workspace.svelte'
  import EntryOpen from './EntryOpen.svelte'

  /** `stream`: the stream of the chat's feature, offered first where a recorded entry is placed. */
  let { writes, stream }: { writes: RecordWrite[]; stream?: string | null } = $props()
  // A recorded decision or preference shows its name only. It opens in place.
  const opened = new SvelteSet<string>()
  const toggle = (id: string) => opened.has(id) ? opened.delete(id) : opened.add(id)
  let hasRecords = $derived(writes.some(write => write.kind !== 'decision' && write.kind !== 'preference'))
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
      {const receipt = $derived(memoryReceipt(write))}
      <li {@attach result(write.result_id)}>
        {#if receipt}
          <button class="link recorded" aria-expanded={opened.has(write.id)} onclick={() => toggle(write.id)}>
            {receipt}<ChevronDown size={13} class={{ turned: opened.has(write.id) }}/>
          </button>
          {#if opened.has(write.id)}<div class="opened"><EntryOpen id={write.id} {stream}/></div>{/if}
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
  .recorded { color: var(--dim); font-weight: 420 }
  .recorded :global(svg) { flex: none; transition: transform .15s }
  .recorded :global(svg.turned) { transform: rotate(180deg) }
  .opened { margin: 4px 0 6px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--canvas) }
  @media (prefers-reduced-motion: reduce) { .recorded :global(svg) { transition: none } }
</style>
