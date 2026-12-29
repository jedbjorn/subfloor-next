<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { ClassValue, HTMLSelectAttributes } from 'svelte/elements'

  // Choose one record from a list: a conversation, a feature, a stream. The browser's own select
  // does the choosing, so the keyboard, a screen reader and a phone's wheel work as they do
  // everywhere. Its closed state is drawn here, because a browser fits one line of its own into
  // whatever height it is given: the chosen option (or `selected`), `meta` beside it, and the
  // chevron. `wrap` lets a long name take the lines it needs. Give it a `label` if it isn't
  // already labelled by a Field or a label element. `size="sm"` fits in a dense row.
  type Props = Omit<HTMLSelectAttributes, 'class' | 'value' | 'children' | 'size'> & {
    label?: string
    value: string
    selected?: string
    meta?: string
    wrap?: boolean
    size?: 'sm'
    class?: ClassValue
    element?: HTMLSelectElement
    children: Snippet
  }
  let { label, value = $bindable(), selected, meta, wrap = false, size, class: klass, element = $bindable(), children, ...rest }: Props = $props()
  let optionText = $state('')

  $effect(() => {
    if (selected !== undefined || !element) return
    const select = element
    const sync = () => { optionText = select.selectedOptions[0]?.text ?? '' }
    // Wait for bind:value to apply, and also follow changes to the options themselves.
    value
    queueMicrotask(sync)
    const options = new MutationObserver(sync)
    options.observe(select, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['value', 'selected'] })
    return () => options.disconnect()
  })
</script>

<span class={['picker', wrap && 'wrap', size === 'sm' && 'sm', klass]}>
  <select aria-label={label} bind:this={element} bind:value {...rest}>
    {@render children()}
  </select>
  <span class="face" aria-hidden="true">
    <span class="chosen">{selected ?? optionText}</span>
    {#if meta}<span class="meta">{meta}</span>{/if}
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 9.5L12 16l6.5-6.5"/></svg>
  </span>
</span>

<style>
  /* Drawn here and not in app.css: screens have wrappers of their own named .picker. */
  .picker {
    --picker-height: var(--field-height);
    position: relative; display: grid; min-width: 0; width: 100%; font-size: 13px; font-weight: 420;
  }
  .sm { --picker-height: 28px; font-size: 12px }
  /* The side padding is for the open list: its rows start where the closed title does. */
  select { position: absolute; inset: 0; height: 100%; padding: 0 12px; appearance: none; color: transparent }
  .sm select { font-size: inherit }
  select :global(option) { color: var(--ink); background: var(--canvas) }
  .face {
    position: relative; display: flex; align-items: center; gap: 10px; min-width: 0;
    height: var(--picker-height); padding: 0 12px; line-height: 1.6; pointer-events: none;
  }
  .chosen { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .meta { flex: none; font-size: 12px; color: var(--faint); font-variant-numeric: tabular-nums }
  svg { flex: none; color: var(--dim) }
  .picker:has(select:disabled) .face { opacity: .48 }
  /* In a form, a long name takes the lines it needs. */
  .wrap .face { height: auto; min-height: var(--picker-height); padding-block: max(0px, calc((var(--picker-height) - 1.6em) / 2)) }
  .wrap .chosen { white-space: normal; overflow-wrap: anywhere }
</style>
