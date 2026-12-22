<script lang="ts">
  import { Status } from './lib/ui'
  import { exposures } from './exposure.svelte'

  // A small mark beside a turn: a secret reached the agent here (opens Check
  // in), or the busy scanner skipped some of this turn's text.
  let { run }: { run: string } = $props()
</script>

{#if exposures.runs.has(run)}
  <Status state="blocked" label="Secret exposed" size="dense"
    onclick={() => window.dispatchEvent(new Event('subfloor:check-in'))}/>
{:else if exposures.unscanned.has(run)}
  <Status state="warning" label="Partly unscanned" size="dense"/>
{/if}
