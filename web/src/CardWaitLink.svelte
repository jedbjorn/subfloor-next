<script lang="ts">
  import type { CardWait } from './api'
  import { workspace as ws } from './workspace.svelte'

  /** The way to what a built card waits for: its pull request, or the reader's own chat. */
  let { wait }: { wait?: CardWait } = $props()
</script>

{#if wait?.url}
  <a class="link small" href={wait.url} target="_blank" rel="noopener noreferrer">Open PR</a>
{:else if wait?.conversation_id}
  <button type="button" class="link small" onclick={() => ws.openThread(wait.conversation_id!, wait.run_id)}>Open chat</button>
{/if}
