<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import { openFeature } from './planView'
  import { teamStages, workDetail, type TeamWork } from './teammates'
  import { Card, GroupLabel, ListRow, Status } from './lib/ui'

  // Teammates' Builds and Sprints, on one feature or in the whole project.
  // Nothing shows while there are none, so a Solo project never sees it.
  let { items, feature = false }: { items: TeamWork[]; feature?: boolean } = $props()
</script>

{#snippet rows()}
  <ul class="list-rows">
    {#each items as item, i (i)}
      {const at = $derived(teamStages[item.stage])}
      {const linked = $derived(!feature && ws.plan.features.some(f => f.id === item.feature?.id) ? item.feature : null)}
      <ListRow title={item.by} detail={workDetail(item, !feature)}
        onclick={linked ? () => openFeature(linked.id) : undefined}>
        {#snippet status()}<Status state={at.state} label={at.label} size="dense" live={false} decorative/>{/snippet}
      </ListRow>
    {/each}
  </ul>
{/snippet}

{#if items.length}
  <section class={{ feature }} aria-label="In progress by teammates">
    {#if feature}
      <h3>In progress by teammates</h3>
      {@render rows()}
    {:else}
      <GroupLabel as="h3" count={items.length}>In progress by teammates</GroupLabel>
      <Card>{@render rows()}</Card>
    {/if}
  </section>
{/if}

<style>
  section { min-width: 0; flex: none }
  .feature { border-top: 1px solid var(--line); padding-top: 14px }
  section:not(.feature) { margin: var(--section-gap) var(--gutter) 0; display: grid; gap: 8px }
  /* A busy team scrolls here, and the board keeps its place. */
  section:not(.feature) ul { max-height: 25dvh; overflow-y: auto }
  .feature :global(.list-row .body) { padding-left: 0; padding-right: 0 }
</style>
