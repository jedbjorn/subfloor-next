<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity'
  import { timestamp } from './api'
  import HelpLink from './HelpLink.svelte'
  import { workloads, type FamilyRefresh } from './models.svelte'
  import { workspace as ws } from './workspace.svelte'

  let { disclose = true, result, previous }: {
    disclose?: boolean; result?: FamilyRefresh; previous?: FamilyRefresh | null
  } = $props()
  let receipt = $derived(result ?? previous)
  let changes = $derived.by(() => {
    if (!receipt) return []
    const projects = new Set(ws.data?.projects.map(p => p.id))
    return receipt.changed.filter(c => projects.has(c.project))
      .sort((a, b) => Number(b.project === ws.project?.id) - Number(a.project === ws.project?.id))
  })
  // Keep the usage meters and model controls close, even across many projects.
  const short = new MediaQuery('(max-height: 640px)')
  let visible = $derived(result ? changes.slice(0, short.current ? 1 : 3) : [])
  let more = $derived(changes.slice(visible.length))
  let totals = $derived(changes.length + ' updated · ' + receipt?.following + ' followed')
</script>

{#snippet update(change: FamilyRefresh['changed'][number])}
  <div class="change">
    <strong>{change.name} · {change.role} · {workloads[change.workload]}</strong>
    <span class="dim"> · {change.slot} · {change.effort} effort</span>
    <div>{change.before} → <b class="good">{change.after}</b></div>
  </div>
{/snippet}

<div class="families small">
  {#if disclose}
    <div class="dim">Refresh updates <HelpLink page="models" section="follow-the-latest-compatible-model" label="followed presets"/> across projects.</div>
  {/if}
  {#if receipt && (result || receipt.following || !receipt.catalog_available)}
    <div role="status">
      <div class="row wrap">
        <strong class="grow">Last refresh</strong>
        <time class="dim" datetime={receipt.checked_at}>{timestamp(receipt.checked_at, true)}</time>
      </div>
      {#if !receipt.catalog_available}
        <span class="warn">Model list unavailable. Presets unchanged.</span>
      {:else if !receipt.following}
        <span class="dim">No presets followed at refresh.</span>
      {:else if result || !changes.length}
        <span class={{good: changes.length > 0}}>{totals}</span>
      {/if}
      {#if receipt.held}
        <div class="warn">Automatic maintenance held {receipt.held} REV {receipt.held === 1 ? 'update' : 'updates'}. Check Admin → Maintenance.</div>
      {/if}
    </div>
    {#each visible as change}{@render update(change)}{/each}
    {#if more.length}
      {#key receipt.checked_at}
        <details>
          <summary>{result ? more.length + (more.length === 1 ? ' more update' : ' more updates') : totals}</summary>
          {#each more as change}{@render update(change)}{/each}
        </details>
      {/key}
    {/if}
  {/if}
</div>

<style>
  .families { overflow-wrap: anywhere }
  .row { margin-top: 5px; gap: 2px 10px }
  .change { border-left: 2px solid var(--edge); padding-left: 9px; margin-top: 8px }
  summary { min-height: 24px; cursor: pointer; color: var(--accent) }
  .change + details { margin-top: 8px }
</style>
