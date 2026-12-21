<script lang="ts">
  let { compact = false }: { compact?: boolean } = $props()
  const id = $props.id()
  let visibility = $state<DocumentVisibilityState>()
  let inView = $state(false)

  function observe(node: SVGSVGElement) {
    const observer = new IntersectionObserver(([entry]) => inView = entry.isIntersecting)
    observer.observe(node)
    return () => observer.disconnect()
  }
</script>

<svelte:document bind:visibilityState={visibility}/>

<!-- An upward wave through the three plates of the Subfloor mark. The
     viewport includes the whole lift, so the surrounding text stays put. -->
<svg class={['thinking', { compact, paused: !inView || visibility !== 'visible' }]}
  {@attach observe} viewBox="0 0 64 64" aria-hidden="true" fill="none" stroke-linejoin="round">
  {#if !compact}
    <defs>
      <linearGradient id="{id}-glass" x2=".8" y2="1">
        <stop stop-color="#bfe0ff"/><stop offset="1" stop-color="#5296ef"/>
      </linearGradient>
      <linearGradient id="{id}-light">
        <stop stop-color="white" stop-opacity="0"/>
        <stop offset=".65" stop-color="white" stop-opacity=".5"/>
        <stop offset="1" stop-color="white" stop-opacity="0"/>
      </linearGradient>
      <clipPath id="{id}-cap"><path d="M5 20 32 6.5 59 20 32 33.5Z"/></clipPath>
    </defs>
    <path d="M6 48 32 35 58 48 32 61Z" fill="#326ac4" opacity=".22"/>
  {/if}
  {#each [2, 1, 0] as level}
    <g transform="translate(0 {level * 12})">
      <g class="plate" style:--delay="{level * -220}ms">
        <path d="M5 20 32 33.5 59 20v4L32 37.5 5 24Z" fill="#204b91"/>
        <path d="M5 20 32 33.5v4L5 24Z" fill="#326bba"/>
        <path d="M5 20 32 6.5 59 20 32 33.5Z"
          fill={level === 2 ? '#3878d2' : level === 1 ? '#61a4ff' : compact ? '#abd5ff' : 'url(#' + id + '-glass)'}
          stroke={level === 0 ? '#c1e2ff' : '#89c2ff'}/>
        {#if !compact}
          <path d="M32 33.5v4" stroke="#90caff"/>
          {#if level === 0}
            <path d="M27 15.5 28 21 18 20.5m14 4 9-4.5" stroke="white" stroke-width="2.2" stroke-linecap="round"/>
          {/if}
          <g clip-path="url(#{id}-cap)">
            <path class="glint" d="M-21 6H5l-10 28h-26Z" fill="url(#{id}-light)"/>
          </g>
        {/if}
      </g>
    </g>
  {/each}
</svg>

<style>
  svg { display: block; flex: none; width: 44px; height: 44px }
  .compact { width: 16px; height: 16px }
  @media (prefers-reduced-motion: no-preference) {
    .plate, .glint { animation: lift 2.6s ease-in-out var(--delay) infinite }
    .glint { animation-name: sweep }
    .paused .plate, .paused .glint { animation-play-state: paused }
  }
  @keyframes lift {
    0%, 68%, 100% { transform: translateY(0) }
    30% { transform: translateY(-5px) }
  }
  @keyframes sweep {
    0%, 6% { transform: translateX(0) }
    56%, 100% { transform: translateX(91px) }
  }
</style>
