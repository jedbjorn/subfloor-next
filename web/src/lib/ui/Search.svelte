<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements'
  import Magnifier from '@lucide/svelte/icons/search'
  import X from '@lucide/svelte/icons/x'

  let { value = $bindable(''), element = $bindable(), ...rest }: Omit<HTMLInputAttributes, 'type' | 'value' | 'children'> & {
    value?: string
    element?: HTMLInputElement
  } = $props()

  function clear() {
    if (!element) return
    value = element.value = ''
    element.dispatchEvent(new Event('input', { bubbles: true }))
    element.focus()
  }
</script>

<div class="search">
  <Magnifier size={15}/>
  <input type="search" autocomplete="off" bind:this={element} bind:value {...rest}/>
  {#if value}
    <button type="button" class="icon" aria-label="Clear search" onclick={clear}><X size={14}/></button>
  {/if}
</div>

<style>
  .search { display: flex; align-items: center; position: relative; min-width: 0; color: var(--dim) }
  .search > :global(svg) { position: absolute; left: 10px; pointer-events: none }
  .search input { padding-inline: 32px; color: var(--ink) }
  input::-webkit-search-cancel-button { display: none }
  button { position: absolute; right: 2px; height: calc(100% - 4px); width: 28px }
</style>
