<script lang="ts" module>
  // One clock for every working mark on the page, so a list breathes together.
  const clock = () => (-((performance.now() / 1000) % 7.2)).toFixed(3) + 's'
</script>

<script lang="ts">
  import './status.css'
  import { glyphs, mark, type Glyph } from './icons'

  let { name, live = true }: {
    name: Glyph
    /** The working mark moves. Off: a still ramp. */
    live?: boolean
  } = $props()
</script>

{#if name === 'working'}
  <!-- A placeholder for the shared working indicator. -->
  <svg class={['ic sf-working', { 'is-live': live }]} style:--sf-clock={clock()} viewBox="0 0 32 32" aria-hidden="true">
    <path class="l3" d={mark.l3}/><path class="l2" d={mark.l2}/><path class="l1" d={mark.l1}/>
  </svg>
{:else}
  <svg class="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
    stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{@html glyphs[name]}</svg>
{/if}
