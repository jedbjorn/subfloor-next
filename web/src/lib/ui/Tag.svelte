<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue } from 'svelte/elements'

  // A word on a row that says what kind of thing it is: a role, a harness, "Active dev". Not for a
  // state (that is `Status`). `tone` tints it: blue for the one in use, amber for a caution.
  // `count` is the small number beside a tab's name.
  let { tone, count = false, class: klass, children, ...rest }: {
    tone?: 'accent' | 'warn'
    count?: boolean
    class?: ClassValue
    title?: string
    'aria-hidden'?: 'true'
    children: Snippet
  } = $props()
</script>

<span class={['tag', tone, count && 'count', klass]} {...rest}>{@render children()}</span>

<style>
  .tag { flex: none; padding: 1px 8px; border: 1px solid var(--line-2); border-radius: 999px; color: var(--soft); font-size: 11.5px; white-space: nowrap }
  .accent, .warn { border-color: transparent; background: color-mix(in srgb, currentColor 10%, transparent); font-weight: 550 }
  .accent { color: var(--accent) }
  .warn { color: var(--amber) }
  .count {
    min-width: 16px; padding: 3px 4px; border: 0; background: var(--selection); color: var(--blue-text);
    font: 500 10px/1 var(--mono); letter-spacing: 0; text-align: center;
  }
</style>
