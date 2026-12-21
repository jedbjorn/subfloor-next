<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAttributes } from 'svelte/elements'

  // The spaced uppercase label: 11 px, 600, +0.14 em. It names a section, a column or a group.
  // Pick the element for the outline (`h2`, `h3`) or leave it a span.
  let { as = 'span', class: klass, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, 'class'> & {
    as?: 'span' | 'div' | 'p' | 'h2' | 'h3' | 'h4'
    class?: ClassValue
    children: Snippet
  } = $props()
</script>

<svelte:element this={as} class={['eyebrow', klass]} {...rest}>{@render children()}</svelte:element>
