<script lang="ts">
  let { checked = $bindable(), disabled = false, compact = false }: { checked: boolean; disabled?: boolean; compact?: boolean } = $props()
</script>

<label class={{compact}} title="Request one DEV follow-up after all jobs finish.">
  <input type="checkbox" bind:checked {disabled} aria-label="Wake DEV when jobs finish"/>
  <span>Wake DEV when jobs finish</span>
  {#if compact}<span>Job wake</span>{/if}
</label>

<style>
  label { display: inline-flex; gap: 7px; align-items: center; color: var(--dim); font-size: 12px; cursor: pointer; min-height: 28px }
  input { width: 14px; height: 14px; accent-color: var(--accent) }
  .compact span:last-child { display: none }
  @media (max-width: 600px) {
    .compact span:first-of-type { display: none }
    .compact span:last-child { display: inline }
  }
</style>
