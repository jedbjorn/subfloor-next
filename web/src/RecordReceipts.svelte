<script lang="ts">
  import Database from '@lucide/svelte/icons/database'
  import { recordLabel, recordNote, recordVerb, type RecordWrite } from './records'
  import { openDoc } from './planView'
  import { workspace as ws } from './workspace.svelte'

  let { writes }: { writes: RecordWrite[] } = $props()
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
    else if (write.kind === 'decision') ws.navigate({ tab: 'Decisions', decision: write.id })
    else ws.navigate({ tab: 'Roadmap', feature: write.id, stream: undefined })
  }
</script>

<div class="receipt small" role="group" aria-label="Records changed">
  <div class="row head"><Database size={14} class="accent"/><strong>Records changed</strong></div>
  <ul>
    {#each writes as write, i (i)}
      {const label = $derived(recordLabel(write, specs, write.id))}
      {const note = $derived(recordNote(write))}
      <li>
        <span class="dim">{recordVerb(write)}</span>
        {#if present(write)}<button class="link" onclick={() => open(write)}>{label}</button>{:else}<span>{label}</span>{/if}
        {#if note}<span class="dim">· {note}</span>{/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  .receipt { padding: 9px 12px; background: var(--canvas); border: 1px solid var(--line); border-radius: 8px; overflow-wrap: anywhere }
  .head { gap: 8px; align-items: center }
  .head :global(svg) { flex: none }
  strong { color: var(--soft); font-size: 12.5px }
  ul { margin: 3px 0 0 22px; padding: 0; list-style: none; display: grid; gap: 2px }
  li .link { min-height: 24px }
</style>
