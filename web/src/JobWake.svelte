<script lang="ts">
  import { Checkbox } from './lib/ui'

  let { checked = $bindable(), role = 'DEV', disabled = false, compact = false }:
    { checked: boolean; role?: string; disabled?: boolean; compact?: boolean } = $props()
</script>

<Checkbox bind:checked {disabled} aria-label="Wake {role} when jobs finish" title="Request one {role} follow-up after all jobs finish."
  class={['job-wake', { compact }]}>
  <span>Wake {role} when jobs finish</span>
  {#if compact}<span>Job wake</span>{/if}
</Checkbox>

<style>
  :global(.job-wake) { display: inline-flex; color: var(--dim); font-size: 12px; min-height: 28px }
  :global(.job-wake.compact span:last-child) { display: none }
  @media (max-width: 600px) {
    :global(.job-wake.compact span:first-of-type) { display: none }
    :global(.job-wake.compact span:last-child) { display: inline }
  }
  /* The question panel beside the chat leaves the row less room. */
  @media (max-width: 1400px) {
    :global(.asks .job-wake.compact span:first-of-type) { display: none }
    :global(.asks .job-wake.compact span:last-child) { display: inline }
  }
</style>
