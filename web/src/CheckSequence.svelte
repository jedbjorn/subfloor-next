<script lang="ts">
  let { labels }: { labels?: string[] } = $props()
</script>

{#if labels?.length}
  <span class="sequence small">Verification{#each labels as label}{' → '}<bdi>{label}</bdi>{/each}</span>
{/if}

<style>
  .sequence { display: block; color: var(--dim); overflow-wrap: anywhere }
  bdi { color: var(--soft); white-space: pre-wrap }
</style>
