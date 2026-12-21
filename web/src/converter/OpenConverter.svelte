<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open'
  let { onclick }: { onclick: () => void } = $props()
</script>

<button class="btn" {onclick} aria-label="Open in MD Converter" title="Open in MD Converter">
  <BookOpen size={15}/><span><span class="prefix">Open in</span> MD Converter</span>
</button>

<style>
  button { color: var(--accent); background: var(--selection); border-color: var(--blue-edge) }
  @media (max-width: 1000px) {
    .prefix { display: none }
    button { font-size: 12px; padding-inline: 8px; gap: 5px }
  }
</style>
