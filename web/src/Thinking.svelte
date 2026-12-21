<script lang="ts">
  import { Working } from './lib/ui'

  // The agent is thinking: the working mark. On the thinking line (one per chat) the floor band
  // nods as the light reaches it; in a row (`compact`) it only breathes.
  let { compact = false }: { compact?: boolean } = $props()
</script>

<Working variant={compact ? 'list' : 'line'} class={['thinking', { compact }]}/>
