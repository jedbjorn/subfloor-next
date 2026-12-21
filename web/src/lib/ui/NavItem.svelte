<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLButtonAttributes } from 'svelte/elements'

  // One item of a navigation row: the spaced uppercase label, and a blue underline when it is the
  // current one. `current` marks the page you are on (the header); `pressed` marks the chosen
  // section of a page (Tabs).
  let { current, pressed, class: klass, children, ...rest }: Omit<HTMLButtonAttributes, 'class'> & {
    current?: boolean; pressed?: boolean; class?: ClassValue; children: Snippet
  } = $props()
</script>

<button type="button" class={['nav-item', klass]} aria-current={current ? 'page' : undefined} aria-pressed={pressed} {...rest}>
  {@render children()}
</button>

<style>
  .nav-item {
    position: relative; flex: none; align-self: stretch; gap: 7px; padding: 0 1px;
    font-size: 11px; line-height: 1; font-weight: 600; letter-spacing: .14em; text-transform: uppercase; color: var(--dim);
  }
  .nav-item:hover:not(:disabled), .nav-item[aria-current], .nav-item[aria-pressed=true] { color: var(--ink) }
  .nav-item[aria-current]::after, .nav-item[aria-pressed=true]::after {
    content: ""; position: absolute; left: 0; right: 0; bottom: -1px; height: 2px; background: var(--blue); border-radius: 2px 2px 0 0;
  }
</style>
