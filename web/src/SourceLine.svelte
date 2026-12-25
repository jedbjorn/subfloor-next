<script lang="ts">
  import { sourceNames, type Source } from './api'

  // Where a value comes from. `reset` is given where this screen set it itself:
  // the way back to what it would inherit.
  let { source, reset, disabled = false }: { source: Source; reset?: () => void; disabled?: boolean } = $props()
</script>

<span class="source row wrap">
  <small class="dim">{sourceNames[source]}</small>
  {#if reset}
    <button type="button" class="link" {disabled} onclick={reset}>{source === 'project' ? 'Use global default' : 'Use suggested'}</button>
  {/if}
</span>

<style>
  .source { gap: 4px 10px; font-size: 12px }
  .link { font-size: 12px; min-height: 24px; padding: 0 }
</style>
