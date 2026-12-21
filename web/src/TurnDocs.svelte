<script lang="ts">
  import { helpLinks } from './documentation'

  let { section }: { section?: string | null } = $props()
  let href = $derived(section && helpLinks.get('/help/' + section.replace('#', '.html#')))
</script>

{#if href}
  <a {href} target="_blank" rel="noopener noreferrer">Subfloor docs</a>
{:else}
  <span>Subfloor docs</span>
{/if}
