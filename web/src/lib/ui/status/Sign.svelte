<script lang="ts">
  import './status.css'
  import { cuts, shapes, type Shape } from './icons'

  // The solid shape of a sign: its mark cut out, or a number in its place.
  let { shape, count }: { shape: Shape; count?: number | string } = $props()
</script>

<svg class="ic" viewBox="0 0 24 24" aria-hidden="true">
  <path d={shapes[shape]} fill="currentColor"/>
  <path d={shapes[shape]} fill="none" stroke="var(--sign-rim, transparent)" stroke-width="1.3"/>
  {#if count === undefined}
    <g fill="none" stroke="var(--on-sign)" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round">{@html cuts[shape]}</g>
  {/if}
</svg>
{#if count !== undefined}<b class="sig-n" aria-hidden="true">{typeof count === 'number' ? Math.min(count, 99) : count}</b>{/if}
