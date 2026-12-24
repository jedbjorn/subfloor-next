<script lang="ts">
  import { modelLine, whyPassed, type Next } from './nextModel'

  // In a picker: the model that runs next when it is not the first choice, and why.
  let { next }: { next?: Next } = $props()
</script>

{#if next?.passed.length}
  <div role="status">
    {#if next.lead}<strong>Next message · {modelLine(next.lead)}</strong>{:else}<strong>No model can run now</strong>{/if}
    {#each next.passed as lead}<div class="warn">{whyPassed(lead)}</div>{/each}
  </div>
{/if}

<style>
  strong { font-weight: 550 }
</style>
