<script lang="ts">
  import './status.css'
  import type { Shape } from './icons'
  import Sign from './Sign.svelte'
  import SlideOut from './SlideOut.svelte'

  // The header count: a sign with the number inside, one per kind present,
  // the stop sign first. Warnings are not counted: they sit where the thing is.
  // The shape drawn for each kind is a parameter.
  let { blocked = 0, you = 0, blockedShape = 'stop', youShape = 'triangle', blockedLabel, youLabel, onselect }: {
    blocked?: number
    you?: number
    blockedShape?: Shape
    youShape?: Shape
    blockedLabel?: string
    youLabel?: string
    onselect?: (kind: 'blocked' | 'you') => void
  } = $props()
</script>

{#if blocked > 0 || you > 0}
  <span class="sig-counts">
    {#if blocked > 0}
      <SlideOut label={blockedLabel ?? blocked + ' blocked'} tone="stop" shape={blockedShape} size={22} dir="l" count digits={blocked > 9 ? 2 : 1}
        data-count="blocked" onclick={() => onselect?.('blocked')}>
        <Sign shape={blockedShape} count={blocked}/>
      </SlideOut>
    {/if}
    {#if you > 0}
      <SlideOut label={youLabel ?? you + (you === 1 ? ' needs you' : ' need you')} tone="warn" shape={youShape} size={22} dir="l" count digits={you > 9 ? 2 : 1}
        data-count="you" onclick={() => onselect?.('you')}>
        <Sign shape={youShape} count={you}/>
      </SlideOut>
    {/if}
  </span>
{/if}
