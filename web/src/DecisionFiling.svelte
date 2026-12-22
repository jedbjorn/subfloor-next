<script lang="ts">
  import type { DecisionFiling } from './records'
  import { reference } from './references'
  import { Status } from './lib/ui'

  // Where a decision goes: what it replaces, the features it governs, and whether it is for later.
  // The same lines read for one that waits, before any of it has happened.
  let { filing, later = true }: { filing: DecisionFiling; /** Off where the card says so itself. */ later?: boolean } = $props()
  let replaces = $derived(filing.replaces ?? [])
  let features = $derived(filing.features ?? [])
</script>

{#if later && filing.later}<div class="small"><Status state="waiting" label="Later" size="dense" written/></div>{/if}
{#if replaces.length}<p class="dim small line">Replaces {replaces.map(d => reference(d, 'Decision')).join(', ')}</p>{/if}
{#if features.length}<p class="dim small line">For {features.map(f => reference(f, 'Feature')).join(', ')}</p>{/if}

<style>
  .line { overflow-wrap: anywhere; font-weight: 400 }
</style>
