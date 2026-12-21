<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAnchorAttributes, HTMLButtonAttributes } from 'svelte/elements'

  // A pill. `primary` is the blue slab with dark text: one per view. The default is the outlined
  // secondary, `quiet` recedes further, `danger` is for an action that removes or stops something.
  // With `href` it is a link that looks the same.
  type Props = Omit<HTMLButtonAttributes, 'class'> & Pick<HTMLAnchorAttributes, 'href' | 'target' | 'rel' | 'download'> & {
    variant?: 'default' | 'primary' | 'quiet' | 'danger'
    size?: 'sm' | 'md' | 'lg'
    class?: ClassValue
    element?: HTMLButtonElement | HTMLAnchorElement
    children: Snippet
  }
  let { variant = 'default', size = 'md', class: klass, element = $bindable(), children, href, ...rest }: Props = $props()
  let classes = $derived(['btn', variant !== 'default' && variant, size === 'sm' && 'compact', size === 'lg' && 'large', klass])
</script>

{#if href !== undefined && href !== null}
  <a bind:this={element} class={classes} {href} {...rest as HTMLAnchorAttributes}>{@render children()}</a>
{:else}
  <button bind:this={element} class={classes} {...rest}>{@render children()}</button>
{/if}
