<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open'
  import { Button } from '../lib/ui'
  let { onclick }: { onclick: () => void } = $props()
</script>

<Button class="open-converter" {onclick} aria-label="Open in MD Converter" title="Open in MD Converter">
  <BookOpen size={15}/><span><span class="prefix">Open in</span> MD Converter</span>
</Button>

<style>
  @media (max-width: 1000px) {
    .prefix { display: none }
    :global(.open-converter) { font-size: 12px; padding-inline: 8px; gap: 5px }
  }
</style>
