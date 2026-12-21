<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue } from 'svelte/elements'
  import Mark from './Mark.svelte'
  import Wordmark from './Wordmark.svelte'

  // The compact lockup: the flat mark and the wordmark with NEXT. `size` is the mark's height:
  // 26 in the header, 20 to 47 anywhere else. Under 20 px use the Mark alone.
  // `children` is laid over the mark's corner (the header's attention dot).
  let { size = 26, idle = false, children, class: klass }: {
    size?: number; idle?: boolean; children?: Snippet; class?: ClassValue
  } = $props()
</script>

<span class={['lockup', klass]} style:gap="{size * 7 / 26}px">
  <span class="mark"><Mark {size} {idle}/>{@render children?.()}</span>
  <Wordmark height={size * 14.945 / 32}/>
</span>

<style>
  .lockup { display: inline-flex; align-items: center; flex: none; min-width: 0 }
  .mark { position: relative; display: block; flex: none }
</style>
