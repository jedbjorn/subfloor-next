<script lang="ts">
  import './status.css'
  import Working from '../Working.svelte'
  import { glyphs, type Glyph } from './icons'

  // One status glyph. Working is the shared working mark: every mark on the
  // page keeps one clock, so a list breathes together.
  let { name, live = true }: {
    name: Glyph
    /** The working mark moves. Off: lit and still. */
    live?: boolean
  } = $props()
</script>

{#if name === 'working'}
  <Working class={['ic', { 'is-live': live }]} rest={!live}/>
{:else}
  <svg class="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"
    stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{@html glyphs[name]}</svg>
{/if}
