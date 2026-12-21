<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLAttributes } from 'svelte/elements'

  // Everything addressed is set in mono: a role (DEV1), a unit (U3), a count. Dim at rest,
  // blue when it is the one in play (`live`).
  let { code, live = false, class: klass, children, ...rest }: Omit<HTMLAttributes<HTMLSpanElement>, 'class'> & {
    code?: string; live?: boolean; class?: ClassValue; children?: Snippet
  } = $props()
</script>

<span class={['code', { live }, klass]} {...rest}>{#if children}{@render children()}{:else}{code}{/if}</span>
