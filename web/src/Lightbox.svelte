<script lang="ts">
  import { onMount } from 'svelte'
  import X from '@lucide/svelte/icons/x'
  import Maximize from '@lucide/svelte/icons/maximize-2'
  import Left from '@lucide/svelte/icons/chevron-left'
  import Right from '@lucide/svelte/icons/chevron-right'
  import { size } from './attach.svelte'
  import AttachSpec from './AttachSpec.svelte'

  // Its own dialog and not the kit's: the whole window, always dark, with no title bar or edges.
  // A picture opened large: the chat dims, the picture takes the middle. Arrows go through the others of its message.
  let { items, start = 0, close }: {
    items: { name: string; bytes: number; src: string; redline?: { id: string; spec?: string } }[]; start?: number; close: () => void
  } = $props()
  // svelte-ignore state_referenced_locally
  let at = $state(start)
  let item = $derived(items[Math.min(at, items.length - 1)])
  let dialog: HTMLDialogElement
  const go = (by: number) => at = (at + by + items.length) % items.length
  onMount(() => {
    dialog.showModal()
    return () => dialog.close()
  })
  async function full() {
    if (document.fullscreenElement) await document.exitFullscreen()
    else await dialog.requestFullscreen().catch(() => {})
  }
</script>

<dialog bind:this={dialog} aria-label={item.name} oncancel={e => { e.preventDefault(); e.stopPropagation(); close() }}
  onkeydown={e => {
    // Arrows in the spec list choose a spec.
    if (e.target instanceof HTMLSelectElement) return
    if (items.length < 2 || (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight')) return
    e.preventDefault()
    go(e.key === 'ArrowLeft' ? -1 : 1)
  }}>
  <div class="bar">
    <b>{item.name}</b><small>{size(item.bytes)}{items.length > 1 ? ' · ' + (at + 1) + ' of ' + items.length : ''}</small>
    <span class="grow"></span>
    {#if item.redline}{#key item.redline.id}<AttachSpec {...item.redline}/>{/key}{/if}
    <button type="button" class="icon" aria-label="Full screen" title="Full screen" onclick={full}><Maximize size={17}/></button>
    <!-- svelte-ignore a11y_autofocus -->
    <button type="button" class="icon" aria-label="Close" title="Close (Esc)" autofocus onclick={close}><X size={19}/></button>
  </div>
  <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
  <div class="stage" onclick={e => { if (e.target === e.currentTarget) close() }}>
    <img src={item.src} alt={item.name}>
    {#if items.length > 1}
      <button type="button" class="nav prev" aria-label="Previous picture" onclick={() => go(-1)}><Left size={22}/></button>
      <button type="button" class="nav next" aria-label="Next picture" onclick={() => go(1)}><Right size={22}/></button>
    {/if}
  </div>
</dialog>

<style>
  dialog {
    position: fixed; inset: 0; width: 100vw; height: 100dvh; max-width: none; max-height: none; margin: 0; padding: 0; border: 0;
    background: rgba(9, 10, 13, .94); color: #ebebf0; animation: sf-fade .16s var(--ease-out);
  }
  dialog[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) }
  dialog::backdrop { background: none }
  .bar { display: flex; align-items: center; gap: 12px; padding: 10px 12px 10px 20px; min-height: 54px; min-width: 0 }
  .bar b { font-size: 13.5px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
  .bar small { flex: none; font-size: 12px; color: #9c9ca9; font-variant-numeric: tabular-nums }
  .icon { flex: none; color: #c1c1cc }
  .icon:hover:not(:disabled) { color: #fff; background: rgba(255, 255, 255, .1) }
  .stage { position: relative; display: grid; place-items: center; min-height: 0; padding: 0 64px 28px; cursor: zoom-out }
  img {
    display: block; max-width: 100%; max-height: 100%; min-height: 0; border-radius: 8px; box-shadow: 0 30px 90px -30px #000; cursor: default;
    background: #fff; animation: rise .26s var(--ease-out);
  }
  .nav { position: absolute; top: calc(50% - 36px); width: 44px; height: 44px; padding: 0; display: grid; place-items: center; border-radius: 50%; color: #ebebf0; background: rgba(255, 255, 255, .08) }
  .nav:hover { background: rgba(255, 255, 255, .18) }
  .prev { left: 10px }
  .next { right: 10px }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) scale(.975) } to { opacity: 1; transform: none } }
  @media (max-width: 600px) {
    .stage { padding: 0 8px 20px }
    .nav { top: auto; bottom: 26px }
    .icon { width: 44px; height: 44px }
  }
</style>
