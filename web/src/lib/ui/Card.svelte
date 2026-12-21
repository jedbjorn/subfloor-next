<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAttributes } from 'svelte/elements'

  // A card is a slab: the panel surface, a hairline, radius 13, lit on its top edge with a thin
  // edge underneath. `pad` gives it the standard record padding and gap. As `details` it is a card
  // that opens: put a `<summary>` first.
  let { as = 'div', pad = false, class: klass, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, 'class'> & {
    as?: 'div' | 'section' | 'article' | 'li' | 'form' | 'aside' | 'details'
    open?: boolean
    pad?: boolean
    class?: ClassValue
    children: Snippet
  } = $props()
</script>

<svelte:element this={as} class={['surface', pad && 'record', klass]} {...rest}>{@render children()}</svelte:element>
