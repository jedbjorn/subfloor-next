<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLSelectAttributes } from 'svelte/elements'

  // Choose one record from a list: a conversation, a feature, a stream. The browser's own select
  // does the choosing, so the keyboard, a screen reader and a phone's wheel work as they do
  // everywhere. Its closed state is drawn here, because a browser fits one line of its own into
  // whatever height it is given: `selected` in ink, cut with an ellipsis, `meta` (a time) beside
  // it, the chevron. `wrap` in a form, where a long name takes the lines it needs. `label` is the
  // accessible name and the options are the children. As tall as an input: a `Button` beside it
  // is `size="field"`.
  type Props = Omit<HTMLSelectAttributes, 'class' | 'value' | 'children'> & {
    label: string
    value: string
    selected: string
    meta?: string
    wrap?: boolean
    class?: ClassValue
    element?: HTMLSelectElement
    children: Snippet
  }
  let { label, value = $bindable(), selected, meta, wrap = false, class: klass, element = $bindable(), children, ...rest }: Props = $props()
</script>

<span class={['picker', wrap && 'wrap', klass]}>
  <select aria-label={label} bind:this={element} bind:value {...rest}>
    {@render children()}
  </select>
  <span class="face" aria-hidden="true">
    <span class="chosen">{selected}</span>
    {#if meta}<span class="meta">{meta}</span>{/if}
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 9.5L12 16l6.5-6.5"/></svg>
  </span>
</span>

<style>
  /* Drawn here and not in app.css: screens have wrappers of their own named .picker. */
  .picker { position: relative; display: grid; min-width: 0; width: 100%; font-size: 13px; font-weight: 420 }
  /* The side padding is for the open list: its rows start where the closed title does. */
  select { position: absolute; inset: 0; height: 100%; padding: 0 12px; appearance: none; color: transparent }
  select :global(option) { color: var(--ink); background: var(--canvas) }
  .face { position: relative; display: flex; align-items: center; gap: 10px; min-width: 0; padding: 9px 12px; line-height: 1.6; pointer-events: none }
  .chosen { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .meta { flex: none; font-size: 12px; color: var(--faint); font-variant-numeric: tabular-nums }
  svg { flex: none; color: var(--dim) }
  .picker:has(select:disabled) .face { opacity: .48 }
  /* In a form, a long name takes the lines it needs. */
  .wrap .chosen { white-space: normal; overflow-wrap: anywhere }
</style>
