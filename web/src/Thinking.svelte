<script lang="ts">
  import { Working } from './lib/ui'

  // The agent is thinking: the working mark on the thinking line, one per chat. The floor band
  // nods as the light reaches it. In a row, use `Working` or a `Status`.
</script>

<Working variant="line" class="thinking"/>

<style>
  /* On the thinking line the mark keeps the width of the phase icons it trades places with. */
  :global(.sf-working.thinking) { margin-inline: 12px }
</style>
