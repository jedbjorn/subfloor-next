<script lang="ts">
  import type { ClassValue } from 'svelte/elements'
  import { bands } from './mark'

  // The flat mark, 16 to 47 px. `idle` is for the header: once every nine seconds the light
  // climbs the stack, and hovering the lockup (.sf-hoverable) opens the stack by a pixel.
  let { size = 26, idle = false, label, class: klass }: {
    size?: number; idle?: boolean; label?: string; class?: ClassValue
  } = $props()
</script>

<svg class={['sf-mark', { idle }, klass]} width={size} height={size} viewBox="0 0 32 32" fill="none"
  role={label ? 'img' : undefined} aria-label={label} aria-hidden={label ? undefined : 'true'}>
  <path class="l3" d={bands.lit}/><path class="l2" d={bands.subfloor}/><path class="l1" d={bands.floor}/>
</svg>

<style>
  svg { display: block; flex: none; overflow: visible }
  .l1 { fill: var(--mark-1) }
  .l2 { fill: var(--mark-2) }
  .l3 { fill: var(--mark-3) }
  .idle path { transition: transform .32s var(--ease-settle), filter .32s var(--ease-out); transform-box: fill-box }
  .idle .l3 { animation: sf-idle-3 9s var(--ease-in-out) infinite }
  .idle .l2 { animation: sf-idle-2 9s var(--ease-in-out) infinite }
  .idle .l1 { animation: sf-idle-1 9s var(--ease-in-out) infinite }
  .idle:hover .l1, :global(.sf-hoverable:hover) .idle .l1 { transform: translateY(-1.25px) }
  .idle:hover .l3, :global(.sf-hoverable:hover) .idle .l3 { transform: translateY(1.25px); filter: brightness(1.18) }
  @keyframes sf-idle-3 { 0%, 86%, 100% { filter: brightness(1) } 90% { filter: brightness(1.3) } }
  @keyframes sf-idle-2 { 0%, 88%, 100% { filter: brightness(1) } 92.5% { filter: brightness(1.22) } }
  @keyframes sf-idle-1 { 0%, 90%, 100% { filter: brightness(1) } 95% { filter: brightness(1.16) } }
  @media (prefers-reduced-motion: reduce) {
    .idle path { animation: none !important; transition: none !important; transform: none !important }
  }
</style>
