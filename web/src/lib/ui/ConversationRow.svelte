<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLButtonAttributes } from 'svelte/elements'

  // One conversation in a history list: its title, one status in the column down the right, and a
  // meta line under it (when it was last active, a role code). The current one is raised. It is a
  // button, so a `Status` inside it is `embedded`. `as="div"` is a row that only marks a place and
  // opens nothing, such as the chat being drafted. The title is cut after two lines; the whole of
  // it is the tooltip.
  let { title, current = false, as = 'button', status, meta, class: klass, ...rest }: Omit<HTMLButtonAttributes, 'class' | 'title'> & {
    title: string
    current?: boolean
    as?: 'button' | 'div'
    status?: Snippet
    meta?: Snippet
    class?: ClassValue
  } = $props()
</script>

<svelte:element this={as} class={['conversation', klass]} aria-current={current ? 'true' : undefined} {title} {...rest}>
  <span class="t">{title}</span>
  {#if status}<span class="s">{@render status()}</span>{/if}
  {#if meta}<span class="m">{@render meta()}</span>{/if}
</svelte:element>
