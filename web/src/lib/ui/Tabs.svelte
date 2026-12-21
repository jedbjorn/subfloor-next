<script lang="ts" generics="T extends string">
  import type { Snippet } from 'svelte'
  import type { ClassValue } from 'svelte/elements'
  import NavItem from './NavItem.svelte'

  // The sections of a page, in the header's nav type: spaced capitals, a blue underline under the
  // chosen one. Give it `items` and a `value`, or put NavItem children inside when an item carries
  // more than a label.
  let { label, items, value, onchange, class: klass, children }: {
    label: string
    items?: { value: T; label: string }[]
    value?: T
    onchange?: (value: T) => void
    class?: ClassValue
    children?: Snippet
  } = $props()
</script>

<div class={['tabs', klass]} role="group" aria-label={label}>
  {#if items}
    {#each items as item (item.value)}
      <NavItem pressed={value === item.value} onclick={() => onchange?.(item.value)}>{item.label}</NavItem>
    {/each}
  {:else}
    {@render children?.()}
  {/if}
</div>

<style>
  .tabs {
    display: flex; flex: 1 1 100%; flex-wrap: wrap; align-items: stretch; gap: 0 26px; min-width: 0; min-height: 38px;
    border-bottom: 1px solid var(--line);
  }
  .tabs :global(.nav-item) { min-height: 38px }
  @media (max-width: 760px) {
    .tabs { gap: 0 18px }
  }
</style>
