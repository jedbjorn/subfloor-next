<script lang="ts">
  import { onMount } from 'svelte'
  import { handover, HANDOVER, inkLines } from './handover'
  import { markMarkup, restingSlabs } from './mark3d'

  // A new chat opens (handover.ts). It ends on the mark as `Mark3D` with a datum draws it, and
  // nothing waits for it. With reduced motion it is that still mark from the start.
  let { size = 96 }: { size?: number } = $props()
  const id = $props.id()

  let mark: SVGGElement
  let ink: SVGGElement
  let datum: HTMLSpanElement

  function frame(t: number) {
    const slabs = restingSlabs()
    const scene = handover(slabs, t)
    const light = document.documentElement.dataset.theme === 'Light'
    mark.innerHTML = markMarkup({ slabs, id, palette: light ? 'light' : 'dark', stroke: Math.max(0.16, Math.min(0.5, 1.9 * 72 / size)) })
    datum.style.transform = `scaleX(${scene.datum})`
    ink.setAttribute('transform', `translate(${scene.x} 0)`)
    ink.setAttribute('opacity', String(scene.ink))
    ink.style.strokeDashoffset = String(1 - scene.written)
  }

  onMount(() => {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return frame(HANDOVER)
    let raf = 0, last = 0, t = 0
    const tick = (now: number) => {
      // A hidden tab or a long task stops the clock, so the slabs never jump.
      if (last) t += Math.min(now - last, 80) / 1000
      last = now
      frame(Math.min(t, HANDOVER))
      if (t < HANDOVER) raf = requestAnimationFrame(tick)
    }
    frame(0)
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  })
</script>

<span class="handover" style:width="{size}px" style:height="{size}px" aria-hidden="true">
  <span class="datum" bind:this={datum}></span>
  <svg viewBox="-36 -36 72 72" fill="none">
    <g bind:this={mark}></g>
    <g class="ink" bind:this={ink}>
      {#each inkLines as line}<line {...line} pathLength="1"/>{/each}
    </g>
  </svg>
</span>

<style>
  .handover { position: relative; display: block; flex: none }
  svg { display: block; position: relative; width: 100%; height: 100%; overflow: visible }
  .ink { stroke: var(--ink); stroke-width: 1.6; stroke-linecap: round; stroke-dasharray: 1 }
  /* The datum of Mark3D, drawn from the left. */
  .datum {
    position: absolute; left: -38%; right: -38%; top: calc(50% + 100% * 14 / 72 - .5px); height: 1px; transform-origin: 0 50%;
    background: linear-gradient(90deg, transparent, var(--mark-3) 14%, var(--mark-3) 86%, transparent);
  }
</style>
