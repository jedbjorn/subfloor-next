<script lang="ts">
  import type { ClassValue } from 'svelte/elements'
  import { glyph, wordmark } from './wordmark'

  // The name is Subfloor NEXT, always with NEXT, in sunset, as tall as the lowercase x.
  // `compact` is the cut for a lockup 20 to 47 px high, `display` from 48 px up.
  let { height = 12.14, cut = 'compact', class: klass }: {
    height?: number; cut?: 'compact' | 'display'; class?: ClassValue
  } = $props()
  let shape = $derived(wordmark[cut])
</script>

<svg class={['wordmark', klass]} viewBox="0 0 {shape.width} {shape.height}" {height}
  width={height * shape.width / shape.height} fill="none" role="img" aria-label="Subfloor Next">
  <g transform="translate({shape.shift} 0)">
    <g class="word">
      {#each shape.word.at as [x, index]}
        <path transform="translate({x} 21) scale({shape.word.scale} {-shape.word.scale})" d={glyph(index)}/>
      {/each}
    </g>
    <g class="next" transform="translate({shape.next.x} 0)">
      {#each shape.next.at as [x, index]}
        <path transform="translate({x} 21) scale({shape.next.scale} {-shape.next.scale})" d={glyph(index)}/>
      {/each}
    </g>
  </g>
</svg>

<style>
  svg { display: block; flex: none }
  .word { fill: var(--ink) }
  .next { fill: var(--next) }
</style>
