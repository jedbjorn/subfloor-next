<script lang="ts">
  import { Working } from './lib/ui'

  // The agent is thinking: the working mark. On the thinking line (one per chat) the floor band
  // nods as the light reaches it; in a row (`compact`) it only breathes.
  let { compact = false }: { compact?: boolean } = $props()
</script>

<Working variant={compact ? 'list' : 'line'} class={['thinking', { compact }]}/>

<style>
  /* On the thinking line the mark keeps the width of the phase icons it trades places with. */
  :global(.sf-working.thinking:not(.compact)) { margin-inline: 12px }
</style>
