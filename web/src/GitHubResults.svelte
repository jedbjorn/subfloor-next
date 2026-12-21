<script lang="ts">
  import { Status } from './lib/ui'
  import { ciStates } from './statusMap'
  import { sourceLabel, type Receipt } from './github'
  let { result: r }: { result: Pick<Receipt, 'ci' | 'checks'> } = $props()
</script>

{#snippet rows(items: Receipt['checks'])}
  {#each items as check}
    <div class="row item">
      <div class="grow">
        <strong><bdi>{check.name}</bdi></strong>
        <div class="small dim">{check.required ? 'Required' : 'Advisory'} · {sourceLabel(check)}</div>
      </div>
      <span class="state"><Status state={ciStates[check.state]} label={check.state} size="dense" written/></span>
    </div>
  {/each}
{/snippet}

{#if r.ci === 'skipped'}
  <p class="dim">CI reads require a matching PR.</p>
{:else if r.ci !== 'off'}
  {#if r.ci === 'incomplete'}
    <p class="warn">CI results are incomplete. Check access and the result limits, then check again.</p>
  {:else if !r.checks.length}
    <p class="dim">No checks or statuses reported.</p>
  {/if}
  {#if r.checks.length <= 6}
    {@render rows(r.checks)}
  {:else}
    {const advisory = $derived(r.checks.filter(c => !c.required))}
    {@render rows(r.checks.filter(c => c.required))}
    {#if advisory.length}
      <details>
        <summary>Advisory · {advisory.filter(c => c.state === 'success').length} of {advisory.length} passed</summary>
        <div class="block">{@render rows(advisory)}</div>
      </details>
    {/if}
  {/if}
{/if}

<style>
  .block { display: grid; grid-template-columns: minmax(0, 1fr); gap: 9px; margin-top: 8px }
  strong { color: var(--ink) }
  summary { cursor: pointer; color: var(--accent) }
  .item { border-top: 1px solid var(--line); padding-top: 8px }
  .state { text-transform: capitalize; font-weight: 500 }
</style>
