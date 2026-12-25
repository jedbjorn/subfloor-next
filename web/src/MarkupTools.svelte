<script lang="ts">
  import Pencil from '@lucide/svelte/icons/pencil'
  import Slash from '@lucide/svelte/icons/slash'
  import Arrow from '@lucide/svelte/icons/move-up-right'
  import Square from '@lucide/svelte/icons/square'
  import Circle from '@lucide/svelte/icons/circle'
  import Type from '@lucide/svelte/icons/type'
  import Undo from '@lucide/svelte/icons/undo-2'
  import { COLORS, MOST, NAMES, SHAPES, type Kind } from './redline'
  import type { Markup } from './markup.svelte'
  import { Picker } from './lib/ui'

  let { markup }: { markup: Markup } = $props()
  const tools = [['pen', Pencil], ['line', Slash], ['arrow', Arrow], ['box', Square], ['circle', Circle], ['text', Type]] as const
  let shape = $derived(SHAPES.includes(markup.tool) ? markup.tool : '')
  let why = $derived(markup.full ? MOST + ' marks is the most' : '')
</script>

<div class="tools" role="toolbar" aria-label="Markup">
  {#each tools as [kind, Icon] (kind)}
    <button type="button" class="icon" aria-label={NAMES[kind]} title={why || NAMES[kind]} disabled={markup.full}
      aria-pressed={markup.tool === kind} onclick={() => markup.tool = kind}><Icon size={16}/></button>
  {/each}
  <span class={['shapes', { on: shape }]} title={why || 'Shapes'}>
    <!-- The select holds no choice, so that picking the same shape again is a choice too. -->
    <Picker label="Shapes" value="" selected={shape ? NAMES[shape as Kind] : 'Shapes'} disabled={markup.full}
      onchange={e => {
        markup.tool = e.currentTarget.value as Kind
        e.currentTarget.value = ''
        // Left on the menu, typing would change it and Escape would close the viewer.
        markup.refocus()
      }}>
      <option value="" disabled hidden>Shapes</option>
      {#each SHAPES as kind (kind)}<option value={kind}>{NAMES[kind]}</option>{/each}
    </Picker>
  </span>
  <span class="colors" role="group" aria-label="Color">
    {#each COLORS as color (color.value)}
      <button type="button" class="swatch" aria-label={color.name} title={color.name} aria-pressed={markup.color === color.value}
        style:--swatch={color.value} onclick={() => markup.color = color.value}></button>
    {/each}
  </span>
  <button type="button" class="icon" aria-label="Undo" title="Undo (Ctrl+Z)" disabled={!markup.past.length} onclick={() => markup.undo()}><Undo size={16}/></button>
</div>

<style>
  .tools { display: flex; flex: none; align-items: center; gap: 2px }
  .icon[aria-pressed=true] { color: var(--on-blue); background: var(--blue) }
  .shapes { width: 116px; margin: 0 6px }
  .shapes.on :global(select) { border-color: var(--blue) }
  .colors { display: flex; gap: 2px; margin-right: 4px }
  .swatch { width: 24px; height: 24px; border-radius: 50%; border: 2px solid transparent }
  .swatch::before { content: ''; width: 14px; height: 14px; border-radius: 50%; background: var(--swatch); box-shadow: 0 0 0 1px var(--dim) }
  .swatch[aria-pressed=true] { border-color: var(--ink) }
</style>
