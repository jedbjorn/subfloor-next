<script lang="ts">
  import { Status } from './lib/ui'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import TurnDocs from './TurnDocs.svelte'
  import { historyStats, type Run } from './api'
  import { describeLead } from './models.svelte'
  import { commandLabel } from './commands'
  import { tokens } from './chatStatus'

  let { run }: { run: Run } = $props()
  let stats = $derived(historyStats(run.context_stats))
  let skills = $derived(run.skills ?? [])
  let label = $derived([describeLead(run), commandLabel(run.commands)].filter(Boolean).join(' · '))
  let read = $derived(run.context_stats && 'context_tokens' in run.context_stats ? run.context_stats.context_tokens : undefined)
</script>

{#if label || stats || skills.length || read}
  <details ontoggle={e => {
    if (e.currentTarget.open) e.currentTarget.scrollIntoView({ block: 'nearest' })
  }}>
    <summary class="row wrap" aria-label="Model, history and skills">
      <ChevronRight size={13}/>
      <span>{label || 'Turn details'}</span>
      {#if read}<span title="Context in this reply's last request">{tokens(read)} context</span>{/if}
      {#if stats?.resumed}<span class="accent">Session resumed</span>{/if}
      {#if stats?.switched}<span class="accent">Model switched</span>{/if}
      {#if stats?.native_compacted}<Status state="warning" label="Native compaction" size="dense" written/>{/if}
      {#if stats?.compacted && !stats.resumed}<Status state="warning" label="History compacted" size="dense" written/>{/if}
      {#if skills.length}<span>{skills.length} {skills.length === 1 ? 'skill' : 'skills'}</span>{/if}
    </summary>
    <div class="info">
      {#if stats?.resumed}
        <p>Resumed without resending the full chat.</p>
      {:else if stats}
        <p><strong>Chat history</strong> · {stats.bytes.toLocaleString()} of {stats.budget.toLocaleString()} bytes</p>
        <p>{stats.turns - stats.compacted} full · {stats.compacted - (stats.omitted ?? 0)} excerpted · {stats.omitted ?? 0} omitted</p>
        {#if stats.switched}<p>The new model received saved chat history.</p>{/if}
      {:else}
        <span>History details unavailable for this turn.</span>
      {/if}
      {#if stats?.native_compacted || stats?.compacted}<p>Your full chat stays saved.</p>{/if}
      {#if skills.length}
        <div class="row wrap">
          <strong>Loaded skills</strong>
          {#each skills as name}
            {#if name === 'subfloor-docs'}
              <TurnDocs section={run.context_stats?.docs?.section}/>
            {:else}
              <code>${name}</code>
            {/if}
          {/each}
        </div>
      {/if}
    </div>
  </details>
{/if}

<style>
  details { color: var(--dim); font-size: 11.5px }
  summary { cursor: pointer; gap: 4px 9px; list-style: none }
  summary::-webkit-details-marker { display: none }
  summary:hover, strong { color: var(--ink) }
  details[open] summary :global(svg) { transform: rotate(90deg) }
  .info { margin-top: 8px; padding: 10px 12px; background: var(--bg); border-radius: 7px; display: grid; gap: 5px; font-size: 12px }
  code { color: var(--accent) }
</style>
