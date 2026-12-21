<script lang="ts">
  import { Checkbox } from './lib/ui'

  let { checked = $bindable(), disabled = false, compact = false }: { checked: boolean; disabled?: boolean; compact?: boolean } = $props()
</script>

<Checkbox bind:checked {disabled} aria-label="Wake DEV when jobs finish" title="Request one DEV follow-up after all jobs finish."
  class={['job-wake', { compact }]}>
  <span>Wake DEV when jobs finish</span>
  {#if compact}<span>Job wake</span>{/if}
</Checkbox>

<style>
  :global(.job-wake) { display: inline-flex; color: var(--dim); font-size: 12px; min-height: 28px }
  :global(.job-wake.compact span:last-child) { display: none }
  @media (max-width: 600px) {
    :global(.job-wake.compact span:first-of-type) { display: none }
    :global(.job-wake.compact span:last-child) { display: inline }
  }
</style>
