<script lang="ts">
  import type { Snippet } from 'svelte'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'

  let { label, value = $bindable(), selected, children, picker = $bindable() }: {
    label: string; value: string; selected: string; children: Snippet
    picker?: HTMLSelectElement
  } = $props()
</script>

<!-- Native select retains its keyboard, screen reader and mobile menu.
     Show the same selection in a wrapping layer above its single-line text. -->
<span class="picker">
  <select aria-label={label} bind:this={picker} bind:value>
    {@render children()}
  </select>
  <span aria-hidden="true">{selected}<ChevronDown size={14}/></span>
</span>

<style>
  .picker { display: grid; position: relative; min-width: 0; width: 100%; font-size: 13px; font-weight: 400 }
  select { position: absolute; inset: 0; height: 100%; padding: 0; appearance: none; color: transparent }
  select :global(option) { color: var(--ink); background: var(--canvas) }
  .picker > span {
    display: flex; align-items: center; justify-content: space-between; gap: 6px; position: relative; padding: 9px 12px;
    overflow-wrap: anywhere; pointer-events: none; line-height: 1.6;
  }
</style>
