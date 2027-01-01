<script lang="ts">
  import type { Verified } from './api'
  import { describeLead } from './models.svelte'
  import { Status } from './lib/ui'
  import { seenStates } from './statusMap'

  // What was seen when the finished work ran, one line per criterion.
  let { found }: { found: Verified } = $props()
</script>

<section class="verified" aria-label="Verification">
  <h4>Verified{found.machines?.length ? ' on ' + found.machines.join(', ') : ''}</h4>
  {#if found.summary}<p>{found.summary}</p>{/if}
  <ul>
    {#each found.criteria as item}
      {const [state, label] = $derived(seenStates[item.result])}
      <li>
        <Status {state} {label} size="dense"/>
        <div>
          <p>{item.criterion}</p>
          <small class="dim">{label}{item.note ? ' · ' + item.note : ''}</small>
        </div>
      </li>
    {/each}
  </ul>
  <p class="small dim">{describeLead(found.lead)}{found.route_reason ? ' · ' + found.route_reason : ''}</p>
</section>

<style>
  .verified { display: grid; gap: 6px }
  h4 { color: var(--ink) }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px }
  li { display: grid; grid-template-columns: auto minmax(0,1fr); gap: 8px; align-items: start }
  p { overflow-wrap: anywhere }
  small { display: block; font-size: 12px; overflow-wrap: anywhere }
</style>
