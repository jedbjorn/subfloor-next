<script lang="ts">
  import type { ClassValue } from 'svelte/elements'
  import { markMarkup } from './mark3d'

  // The glass mark at its one view (yaw 45, elevation 30), for 48 px and up. Under 48 px use Mark.
  // `datum` stands it on the sunset hairline through its lit slab, as in a composition.
  let { size = 96, datum = false, label, class: klass }: {
    size?: number; datum?: boolean; label?: string; class?: ClassValue
  } = $props()
  const id = $props.id()
  // Edge lines stay near 2 px: 0.5 units up to about 320 px, finer above.
  let stroke = $derived(Math.max(0.16, Math.min(0.5, 1.9 * 72 / size)))
</script>

<span class={['mark3d', { datum }, klass]} style:width="{size}px" style:height="{size}px"
  role={label ? 'img' : undefined} aria-label={label} aria-hidden={label ? undefined : 'true'}>
  {#each ['dark', 'light'] as const as palette}
    <svg class={palette} viewBox="-36 -36 72 72" fill="none">
      {@html markMarkup({ palette, stroke, id: id + palette })}
    </svg>
  {/each}
</span>

<style>
  .mark3d { position: relative; display: block; flex: none }
  svg { display: block; position: relative; width: 100%; height: 100%; overflow: visible }
  .light, :global([data-theme=Light]) .dark { display: none }
  :global([data-theme=Light]) .light { display: block }
  /* The datum passes through the mid-height of the lit slab's edge: 14 of 72 units below the centre. */
  .datum::before {
    content: ""; position: absolute; left: -38%; right: -38%; top: calc(50% + 100% * 14 / 72 - .5px); height: 1px;
    background: linear-gradient(90deg, transparent, var(--mark-3) 14%, var(--mark-3) 86%, transparent);
  }
</style>
