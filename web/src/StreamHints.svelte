<script lang="ts">
  import GitBranch from '@lucide/svelte/icons/git-branch'
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import { destinations } from './planView'
  import { workspace as ws } from './workspace.svelte'
  import { featureLabel, streamLabel } from './references'
  import { matchingStreams, streamChoices } from './streamChoices'

  let { stream, editing, title, summary, choose }: {
    stream: string; editing?: string; title: string; summary: string; choose: (id: string) => void
  } = $props()
  let compare = $state(false)
  let choices = $derived(streamChoices(destinations(), ws.plan.features, editing))
  let current = $derived(choices.find(s => s.id === stream))
  let matches = $derived(matchingStreams(choices, title, summary))
</script>

{#snippet context(item: typeof choices[number])}
  {#if item.purpose}<span class="purpose">{item.purpose}</span>{/if}
  {#if item.cards.length}<span class="examples dim">{item.cards.map(card => featureLabel(card)).join(' · ')}</span>{/if}
{/snippet}

{#if current && (current.purpose || current.cards.length)}
  <div class="hints small">{@render context(current)}</div>
{:else if !stream && choices.length}
  <div class="hints small">
    <div class="row wrap">
      {#if !compare && matches.length}
        <span class="dim grow">Matching streams</span>
      {/if}
      {#if compare || matches.length < choices.length}
        <button type="button" class="link" aria-expanded={compare} onclick={() => compare = !compare}>
          {compare ? 'Hide all streams' : 'Compare streams · ' + choices.length}
        </button>
      {/if}
    </div>
    {#if compare || matches.length}
      <div class="candidates">
        {#each compare ? choices : matches as item (item.id)}
          <button type="button" aria-label={'Choose ' + streamLabel(item)} aria-describedby={'hint-' + item.id}
            onclick={() => { compare = false; choose(item.id) }}>
            <span class="grow">
              <strong class="row accent"><GitBranch size={13}/>{streamLabel(item)}</strong>
              <span id={'hint-' + item.id}>{@render context(item)}</span>
            </span>
            <ArrowRight size={14} class="accent"/>
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .hints { margin-top: -10px; color: var(--soft) }
  .purpose, .examples { display: block }
  .candidates { margin-top: 6px; border: 1px solid var(--line); border-radius: 8px; overflow-y: auto; max-height: 200px }
  .candidates button { width: 100%; padding: 8px 11px; text-align: left; gap: 12px }
  .candidates button + button { border-top: 1px solid var(--line) }
  .candidates button:hover, .candidates button:focus-visible { background: var(--selection); outline-offset: -2px }
</style>
