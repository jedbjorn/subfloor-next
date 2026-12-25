<script lang="ts">
  // The line chart of Token analytics: hover or the arrow keys read one day.
  import { monotonePath, niceMax, tokens, type Bucket, type Measure, type Mode } from './analytics'

  let { title, days, mode, measure }: { title: string; days: Bucket[]; mode: Mode; measure: Measure } = $props()
  const W = 860, H = 180, L = 48, R = 14, T = 10, B = 22
  const iw = W - L - R, ih = H - T - B
  let perHour = $derived(mode === 'hours' && measure !== 'agents')
  let empty = $derived(perHour && !days.some(b => b.hours > 0))
  let ymax = $derived(niceMax(Math.max(...days.map(b => b.value ?? 0))))
  const x = (i: number) => L + (days.length === 1 ? iw / 2 : (i / (days.length - 1)) * iw)
  const y = (v: number) => T + ih - (v / ymax) * ih
  // Shell Hours: a day with no recorded hours has no rate. The line joins its
  // neighbours, never drawn as 0, which would read as efficient.
  let on = $derived.by(() => {
    const shown = days.map((_, i) => i).filter(i => !perHour || days[i].hours > 0)
    return shown.length ? shown : [days.length - 1]
  })
  let pts = $derived(on.map(i => [x(i), y(days[i].value ?? 0)] as [number, number]))
  let line = $derived(monotonePath(pts))
  let area = $derived(`${line}L${pts[pts.length - 1][0]},${y(0)}L${pts[0][0]},${y(0)}Z`)
  const label = (i: number) => days[i].date.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })

  let at = $state(-1)
  let tipWidth = $state(0)
  let point = $derived(at >= 0 && at < pts.length ? pts[at] : undefined)
  let day = $derived(point ? days[on[at]] : undefined)
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`
  const pad = (n: number) => String(n).padStart(2, '0')
  let count = $derived(!day ? '' : measure === 'agents' || mode === 'avg' ? plural(day.agents.size, 'shell')
    : mode === 'hours' ? `${day.hours < 10 ? day.hours.toFixed(1) : Math.round(day.hours)} hours`
    : plural(day.projects.size, 'project'))

  function move(e: PointerEvent & { currentTarget: SVGSVGElement }) {
    const r = e.currentTarget.getBoundingClientRect()
    const px = ((e.clientX - r.left) / r.width) * W
    let best = 0
    for (let i = 1; i < pts.length; i++) if (Math.abs(pts[i][0] - px) < Math.abs(pts[best][0] - px)) best = i
    at = best
  }
  function keys(e: KeyboardEvent) {
    if (e.key === 'ArrowRight') { at = Math.min(at + 1, pts.length - 1); e.preventDefault() }
    else if (e.key === 'ArrowLeft') { at = Math.max(at - 1, 0); e.preventDefault() }
    else if (e.key === 'Escape') at = -1
  }
</script>

{#if empty}
  <div class="wrap">
    <div class="title">{title}</div>
    <div class="empty-chart dim" role="status">No recorded shell activity in this window. Hourly rates are unavailable.</div>
  </div>
{:else}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div class="wrap" tabindex="0" role="group" aria-label={title} onkeydown={keys} onblur={() => at = -1}>
    <div class="title">{title}</div>
    <svg viewBox="0 0 {W} {H}" role="img" aria-label={title} onpointermove={move} onpointerleave={() => at = -1}>
      {#each [0, ymax / 2, ymax] as v}
        <line class="grid" x1={L} x2={W - R} y1={y(v)} y2={y(v)}/>
        <text class="tick" x={L - 6} y={y(v) + 3} text-anchor="end">{tokens(v)}</text>
      {/each}
      <text class="tick" x={x(0)} y={H - 6} text-anchor="start">{label(0)}</text>
      <text class="tick" x={x(Math.floor(days.length / 2))} y={H - 6} text-anchor="middle">{label(Math.floor(days.length / 2))}</text>
      <text class="tick" x={x(days.length - 1)} y={H - 6} text-anchor="end">{label(days.length - 1)}</text>
      <path class="area" d={area}/>
      <path class="line" d={line}/>
      {#if point}
        <line class="cross" x1={point[0]} x2={point[0]} y1={T} y2={T + ih}/>
        <circle class="dot" cx={point[0]} cy={point[1]} r="4"/>
      {/if}
    </svg>
    {#if point && day}
      <div class="tip" bind:offsetWidth={tipWidth}
        style:left="calc({(point[0] / W) * 100}% - {Math.round((point[0] - L) / iw * tipWidth)}px)"
        style:top="{Math.max(0, (point[1] / H) * 100 - 18)}%">
        <b>{pad(day.date.getMonth() + 1)}-{pad(day.date.getDate())}</b>
        {#if measure !== 'agents'}
          <br>{tokens(day.value)} tok{mode === 'avg' ? ' / shell' : mode === 'hours' ? ' / hr' : ''}
        {/if}
        <br><span class="dim">{count}</span>
      </div>
    {/if}
  </div>
{/if}

<style>
  .wrap { position: relative }
  .title { margin: 2px 0 8px; font-size: 16.5px; font-weight: 600 }
  .empty-chart { display: grid; min-height: 180px; place-items: center; text-align: center }
  svg { display: block; width: 100%; height: auto }
  .grid { stroke: var(--line); stroke-width: 1 }
  .tick { fill: var(--dim); font-size: 10px }
  .line { fill: none; stroke: var(--blue); stroke-width: 2; stroke-linejoin: round; stroke-linecap: round }
  .area { fill: var(--blue); opacity: .1 }
  .cross { stroke: var(--dim); stroke-width: 1 }
  .dot { fill: var(--blue); stroke: var(--panel); stroke-width: 2 }
  .tip {
    position: absolute; padding: 4px 8px; border: 1px solid var(--line-2); border-radius: 6px;
    background: var(--raised); box-shadow: var(--shadow); pointer-events: none; white-space: nowrap; font-size: 12.5px;
  }
</style>
