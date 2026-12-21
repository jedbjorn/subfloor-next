<script lang="ts">
  import type { ClassValue } from 'svelte/elements'
  import { bands, clockOffset } from './mark'

  // The working indicator: the light climbs from the lit slab to the floor, band by band.
  // `list` (the default) is for rows: opacity only, low and slow. `line` is the thinking line,
  // one per chat: the same climb, and the floor band gives a small nod as the light reaches it.
  // Every mark on the page keeps one clock, so a list breathes together instead of twinkling.
  // `rest`: the work is done. All three lit, still, for the moment before the result takes over.
  let { variant = 'list', size, rest = false, class: klass }: {
    variant?: 'list' | 'line'; size?: number; rest?: boolean; class?: ClassValue
  } = $props()
  let px = $derived(size ?? (variant === 'line' ? 20 : 16))
  let visibility = $state<DocumentVisibilityState>()
  let inView = $state(false)
  let paused = $derived(!inView || visibility !== 'visible')
  // A mark that was out of sight rejoins the page's clock when it comes back.
  let clock = $derived(paused ? '0s' : clockOffset(performance.now()))

  function observe(node: SVGSVGElement) {
    const observer = new IntersectionObserver(([entry]) => inView = entry.isIntersecting)
    observer.observe(node)
    return () => observer.disconnect()
  }
</script>

<svelte:document bind:visibilityState={visibility}/>

<svg class={['sf-working', variant, { rest, paused }, klass]} {@attach observe} style:--sf-clock={clock}
  width={px} height={px} viewBox="0 0 32 32" fill="none" aria-hidden="true">
  {#key clock}
    <path class="plate l3" d={bands.lit}/><path class="plate l2" d={bands.subfloor}/><path class="plate l1" d={bands.floor}/>
  {/key}
</svg>

<style>
  svg { display: block; flex: none; overflow: visible }
  .l1 { fill: var(--mark-1) }
  .l2 { fill: var(--mark-2) }
  .l3 { fill: var(--mark-3) }
  path { opacity: .34; animation: sf-work 2.4s var(--ease-in-out) infinite; transform-box: fill-box; transform-origin: 50% 100% }
  .l3 { animation-delay: var(--sf-clock, 0s) }
  .l2 { animation-delay: calc(var(--sf-clock, 0s) + .2s) }
  .l1 { animation-delay: calc(var(--sf-clock, 0s) + .4s) }
  @keyframes sf-work {
    0% { opacity: .34 }
    24% { opacity: 1 }
    52% { opacity: 1 }
    84%, 100% { opacity: .34 }
  }
  .line path { opacity: .26; animation-name: sf-work-line; animation-duration: 1.8s }
  .line .l2 { animation-delay: calc(var(--sf-clock, 0s) + .16s) }
  .line .l1 { animation-name: sf-work-nod; animation-delay: calc(var(--sf-clock, 0s) + .32s) }
  @keyframes sf-work-line {
    0% { opacity: .26 }
    22% { opacity: 1 }
    52% { opacity: 1 }
    82%, 100% { opacity: .26 }
  }
  /* The nod: up with a stretch, down with a squash, settle. One movement, no bounce after. */
  @keyframes sf-work-nod {
    0% { opacity: .26; transform: none; animation-timing-function: cubic-bezier(.3, 0, .3, 1) }
    14% { opacity: .9; transform: translateY(.6px) scale(1.03, .9); animation-timing-function: cubic-bezier(.2, .8, .3, 1) }
    30% { opacity: 1; transform: translateY(-2.2px) scale(.985, 1.08); animation-timing-function: cubic-bezier(.5, 0, .8, .4) }
    44% { opacity: 1; transform: translateY(.4px) scale(1.025, .92); animation-timing-function: cubic-bezier(.2, .8, .3, 1) }
    56% { opacity: 1; transform: none }
    82%, 100% { opacity: .26; transform: none }
  }
  .paused path { animation-play-state: paused }
  .rest path { animation: none; opacity: 1; transition: opacity .3s var(--ease-out) }
  /* Reduced motion: a still ramp. */
  @media (prefers-reduced-motion: reduce) {
    path { animation: none !important; transition: none !important; transform: none !important; opacity: 1 }
    .l2 { opacity: .7 }
    .l1 { opacity: .4 }
    .rest path { opacity: 1 }
  }
</style>
