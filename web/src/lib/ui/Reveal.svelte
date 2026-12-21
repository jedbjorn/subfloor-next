<script lang="ts">
  import { onMount } from 'svelte'
  import { markMarkup, restingSlabs } from './mark3d'
  import { arrive, END, outCubic, outQuint, span, TOTAL } from './reveal'
  import { glyph, wordmark } from './wordmark'

  // The reveal, on app start: the mark arrives, the floor slab lands a little off, notices and hops
  // square, the light comes up and the name arrives. About four seconds, once. Any key or click
  // ends it. The app loads behind it the whole time. With reduced motion: the finished lockup,
  // then a fade.
  let { done }: { done: () => void } = $props()

  // The lockup, in its own units: the mark 48 wide on a 52 high line, a gap of 12, then the name.
  const name = wordmark.display
  const width = 48 + 12 + name.width
  const padX = 34, padY = 30
  const view = { x: -padX, y: -padY, w: width + 2 * padX, h: 52 + 2 * padY }
  const id = $props.id()

  let stage: SVGSVGElement
  let mark: SVGGElement
  let line: SVGRectElement
  let word: SVGGElement
  let leaving = $state(false)

  function frame(t: number) {
    const slabs = restingSlabs()
    const scene = arrive(slabs, t)
    const light = document.documentElement.dataset.theme === 'Light'
    // keep the edge lines near 2 px whatever the stage size
    const scale = Math.min(stage.clientWidth / view.w, stage.clientHeight / view.h) || 3
    mark.innerHTML = markMarkup({
      yaw: 45 - 52 * (1 - scene.cam), pitch: 30 - 17 * (1 - scene.cam), slabs, id,
      palette: light ? 'light' : 'dark', stroke: Math.max(0.16, Math.min(0.5, 1.9 / scale)),
    })
    // the datum draws from the mark outward, rests dim, and comes up once with the light
    const drawn = outQuint(span(t, 0, 0.6))
    line.setAttribute('transform', `translate(${24 * (1 - drawn)} 0) scale(${drawn} 1)`)
    line.setAttribute('opacity', String((drawn > 0 ? 1 : 0) * (0.34 + 0.66 * Math.max(1 - span(t, 0.9, 1.5), scene.pulse))))
    const named = outCubic(span(t, END - 0.35, END + 0.4))
    word.setAttribute('opacity', String(named))
    word.setAttribute('transform', `translate(${60 - 5 * (1 - named)} 15)`)
  }

  let gone = 0
  function leave() {
    if (leaving) return
    leaving = true
    // The fade ends it. Should the fade not run, it still ends.
    gone = window.setTimeout(done, 600)
  }

  onMount(() => {
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches
    let raf = 0, rest = 0, last = 0, t = 0
    if (still) {
      frame(TOTAL)
      rest = window.setTimeout(leave, 900)
    } else {
      frame(0)
      const tick = (now: number) => {
        // A hidden tab or a long task stops the clock, so the slabs never jump.
        if (last) t += Math.min(now - last, 80) / 1000
        last = now
        if (t >= TOTAL) { frame(TOTAL); rest = window.setTimeout(leave, 260); return }
        frame(t)
        raf = requestAnimationFrame(tick)
      }
      raf = requestAnimationFrame(tick)
    }
    const skip = () => leave()
    window.addEventListener('keydown', skip, true)
    window.addEventListener('pointerdown', skip, true)
    return () => {
      cancelAnimationFrame(raf)
      clearTimeout(rest)
      clearTimeout(gone)
      window.removeEventListener('keydown', skip, true)
      window.removeEventListener('pointerdown', skip, true)
    }
  })
</script>

<div class={['reveal', { leaving }]} aria-hidden="true"
  onanimationend={event => { if (event.target === event.currentTarget && leaving) done() }}>
  <svg bind:this={stage} viewBox="{view.x} {view.y} {view.w} {view.h}" fill="none">
    <defs>
      <linearGradient id="{id}-datum" gradientUnits="userSpaceOnUse" x1={view.x} y1="0" x2={view.x + view.w} y2="0">
        <stop offset="0" stop-color="var(--mark-3)" stop-opacity="0"/>
        <stop offset=".12" stop-color="var(--mark-3)"/>
        <stop offset=".88" stop-color="var(--mark-3)"/>
        <stop offset="1" stop-color="var(--mark-3)" stop-opacity="0"/>
      </linearGradient>
    </defs>
    <!-- the datum passes through the mid-height of the lit slab's edge -->
    <rect bind:this={line} x={view.x} y="39.7" width={view.w} height=".6" fill="url(#{id}-datum)" opacity="0"/>
    <g bind:this={mark} transform="translate(24 26)"></g>
    <g bind:this={word} opacity="0">
      <g transform="translate({name.shift} 0)">
        <g class="word">
          {#each name.word.at as [x, index]}
            <path transform="translate({x} 21) scale({name.word.scale} {-name.word.scale})" d={glyph(index)}/>
          {/each}
        </g>
        <g class="next" transform="translate({name.next.x} 0)">
          {#each name.next.at as [x, index]}
            <path transform="translate({x} 21) scale({name.next.scale} {-name.next.scale})" d={glyph(index)}/>
          {/each}
        </g>
      </g>
    </g>
  </svg>
</div>

<style>
  .reveal {
    position: fixed; inset: 0; z-index: 1000; display: grid; place-items: center; overflow: hidden;
    background: var(--bg); cursor: default;
  }
  svg { display: block; width: min(880px, 92vw); height: auto; max-height: 80dvh; overflow: visible }
  .word { fill: var(--ink) }
  .next { fill: var(--next) }
  .leaving { animation: leave .28s var(--ease-in-out) both; pointer-events: none }
  @keyframes leave { to { opacity: 0 } }
  @media (prefers-reduced-motion: reduce) {
    .leaving { animation: leave .2s linear both !important; animation-duration: .2s !important }
  }
</style>
