<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAnchorAttributes, HTMLButtonAttributes } from 'svelte/elements'

  // A pill. `primary` is the blue slab with dark text: one per view. The default is the outlined
  // secondary, `quiet` recedes further, `danger` is for an action that removes something for good.
  // To stop a run, a job or a check use `Stop`: an ordinary action, never red.
  // With `href` it is a link that looks the same. `round` is an icon alone: give it an `aria-label`.
  // `size="field"` stands as tall as the input beside it.
  type Props = Omit<HTMLButtonAttributes, 'class'> & Pick<HTMLAnchorAttributes, 'href' | 'target' | 'rel' | 'download'> & {
    variant?: 'default' | 'primary' | 'quiet' | 'danger'
    size?: 'sm' | 'md' | 'lg' | 'field'
    round?: boolean
    class?: ClassValue
    element?: HTMLButtonElement | HTMLAnchorElement
    children: Snippet
  }
  let { variant = 'default', size = 'md', round = false, class: klass, element = $bindable(), children, href, ...rest }: Props = $props()
  let classes = $derived(['btn', variant !== 'default' && variant, size === 'sm' && 'compact', size === 'lg' && 'large', size === 'field' && 'beside', round && 'round', klass])
</script>

{#if href !== undefined && href !== null}
  <a bind:this={element} class={classes} {href} {...rest as HTMLAnchorAttributes}>{@render children()}</a>
{:else}
  <button bind:this={element} class={classes} {...rest}>{@render children()}</button>
{/if}
