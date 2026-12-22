<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAttributes } from 'svelte/elements'

  // The label over one group inside a list or a column: the spaced label, how many the group
  // holds, and a hairline out to the edge that shows where the group starts. One per group; the
  // rows under it do not repeat it. `as` is the heading level for the outline. `id` goes on the
  // heading, so a row can point at it with `aria-describedby`.
  let { as = 'h3', count, id, class: klass, children, ...rest }: Omit<HTMLAttributes<HTMLElement>, 'class'> & {
    as?: 'h2' | 'h3' | 'h4' | 'span'
    count?: number
    class?: ClassValue
    children: Snippet
  } = $props()
</script>

<div class={['group-label', klass]} {...rest}>
  <svelte:element this={as} {id} class="eyebrow">{@render children()}</svelte:element>
  {#if count !== undefined}<span class="mono">{count}</span>{/if}
</div>
