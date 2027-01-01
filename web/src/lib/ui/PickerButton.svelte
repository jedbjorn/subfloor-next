<script lang="ts">
  import type { ClassValue, HTMLButtonAttributes } from 'svelte/elements'

  // The picker's closed face as a button. Use it where choosing opens a list of whole rows (a
  // drawer of conversations with their status) that the browser's select would flatten to text.
  // `selected` in ink, cut with an ellipsis, one `meta` beside it, the chevron. `label` is the
  // accessible name and says what opens. As tall as an input.
  let { label, selected, meta, class: klass, element = $bindable(), ...rest }: Omit<HTMLButtonAttributes, 'class' | 'children'> & {
    label: string
    selected: string
    meta?: string
    class?: ClassValue
    element?: HTMLButtonElement
  } = $props()
</script>

<button bind:this={element} class={['picker-button', klass]} aria-label={label} aria-haspopup="dialog" {...rest}>
  <span class="chosen">{selected}</span>
  {#if meta}<span class="meta">{meta}</span>{/if}
  <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5.5 9.5L12 16l6.5-6.5"/></svg>
</button>

<style>
  /* The same face as Picker: a well with a control edge, as tall as an input. */
  .picker-button {
    display: flex; align-items: center; justify-content: flex-start; gap: 10px; min-width: 0; width: 100%;
    height: var(--field-height); padding: 0 12px; line-height: 1.6; font-size: 13px; font-weight: 420; text-align: left;
    background: var(--well); border: 1px solid var(--line-2); border-radius: var(--control-radius);
  }
  .picker-button:hover:not(:disabled) { border-color: var(--dim) }
  .picker-button:focus-visible { outline: 0; border-color: var(--blue); box-shadow: 0 0 0 3px var(--blue-wash) }
  .chosen { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .meta { flex: none; font-size: 12px; color: var(--faint); font-variant-numeric: tabular-nums }
  svg { flex: none; color: var(--dim) }
</style>
