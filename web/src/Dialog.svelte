<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import X from '@lucide/svelte/icons/x'

  // `middle`: tools that stand in the middle of the title bar, between the title and the actions.
  let { title, close, children, large = false, drawer = false, actions, footer, middle, preview = false }: {
    preview?: boolean
    title: string; close: () => void; children: Snippet; large?: boolean; drawer?: boolean | 'left'; actions?: Snippet; footer?: Snippet; middle?: Snippet
  } = $props()
  let dialog: HTMLDialogElement
  // WebKit's search box keeps Escape to clear itself, even with nothing to clear.
  function escape(event: KeyboardEvent) {
    const box = event.target as HTMLInputElement
    if (event.key !== 'Escape' || event.isComposing || box.type !== 'search' || box.value || box.closest('dialog') !== dialog) return
    event.preventDefault()
    close()
  }
  onMount(() => {
    const previous = document.activeElement
    // Hover should leave the caret in the composer. Opening a native
    // modal (or calling show()) would move focus into this drawer.
    if (preview) {
      dialog.open = true
      let timeout: ReturnType<typeof setTimeout>
      const outside = (e: Event) => !dialog.contains(e.target as Node)
      const dismiss = (e: Event) => { if (outside(e)) close() }
      const leave = (e: PointerEvent) => {
        clearTimeout(timeout)
        if (outside(e) && !dialog.contains(document.activeElement)) timeout = setTimeout(close, 180)
      }
      const key = (e: KeyboardEvent) => {
        if (e.key !== 'Escape' || e.isComposing || document.querySelector('dialog:modal')) return
        e.preventDefault()
        e.stopPropagation()
        close()
      }
      document.addEventListener('keydown', key, true)
      document.addEventListener('pointerdown', dismiss, true)
      document.addEventListener('pointerover', leave)
      document.addEventListener('focusin', dismiss)
      return () => {
        clearTimeout(timeout)
        document.removeEventListener('keydown', key, true)
        document.removeEventListener('pointerdown', dismiss, true)
        document.removeEventListener('pointerover', leave)
        document.removeEventListener('focusin', dismiss)
        dialog.close()
        if (document.activeElement === document.body && previous instanceof HTMLElement) previous.focus({preventScroll: true})
      }
    }
    dialog.showModal()
    dialog.querySelector<HTMLElement>('[data-focus]')?.focus()
    return () => {
      dialog.close()
      // Removal can happen before native focus restoration.
      if (drawer && previous instanceof HTMLElement && document.activeElement === document.body) previous.focus()
    }
  })
</script>

<dialog bind:this={dialog} aria-label={title} class={{large, drawer: !!drawer, left: drawer === 'left', preview}}
  onkeydown={escape}
  oncancel={(event) => { event.preventDefault(); close() }}
  onpointerdown={(event) => {
    if (event.target === dialog) {
      event.preventDefault()
      close()
    }
  }}>
  <div class="content">
    <div class="bar row">
      <h2 class="grow truncate" title={title}>{title}</h2>
      {#if middle}
        {@render middle()}
        <div class="row end grow">{@render end()}</div>
      {:else}
        {@render end()}
      {/if}
    </div>
    <div class="body">{@render children()}</div>
    {@render footer?.()}
  </div>
</dialog>

{#snippet end()}
  {@render actions?.()}
  <button class="icon" type="button" onclick={close} aria-label="Close" title="Close (Esc)"><X size={18}/></button>
{/snippet}

<style>
  dialog {
    padding: 0;
    border-radius: 14px;
    background: var(--panel);
    border: 1px solid var(--line-2);
    box-shadow: var(--lit), var(--lift-2);
    width: min(520px, 94vw);
    max-height: 92dvh;
  }
  /* The scrim is the one place a surface is see-through: the work stays in view behind it. */
  dialog::backdrop { background: var(--scrim) }
  @media (prefers-reduced-motion: no-preference) {
    dialog[open], dialog[open]::backdrop { animation: sf-fade .16s var(--ease-out) }
  }
  dialog.large { width: min(1500px,96vw); height: 92dvh }
  .content { display: flex; flex-direction: column; max-height: calc(92dvh - 2px); height: 100% }
  .bar { padding: 12px 14px 12px 22px; border-bottom: 1px solid var(--line); flex: none }
  /* The buttons keep their width: it is the title that gives way to the tools. */
  .end { justify-content: flex-end; min-width: max-content }
  .body { flex: 1; padding: 22px; overflow: auto }
  .large > .content > .body { padding: 0; background: var(--canvas) }
  dialog.drawer {
    margin: 0 0 0 auto; border: 0; border-left: 1px solid var(--edge); border-radius: 0;
    background: var(--bg); color: var(--ink); width: min(var(--drawer-width),100vw); max-width: 100vw;
    height: 100dvh; max-height: 100dvh;
  }
  dialog.drawer.left { margin: 0 auto 0 0; border-left: none; border-right: 1px solid var(--edge) }
  dialog.drawer.preview {
    position: fixed; inset: var(--header-height) auto 0 0; z-index: 6;
    height: calc(100dvh - var(--header-height));
  }
  /* A drawer leaves the page readable beside it: a lighter scrim. */
  .drawer::backdrop { background: color-mix(in srgb, var(--scrim) 46%, transparent) }
  .drawer > .content { max-height: 100dvh }
  .drawer > .content > .body { overscroll-behavior: contain; padding-bottom: max(24px,env(safe-area-inset-bottom)) }
  @media (max-width: 600px) {
    dialog.large { width: 100vw; max-width: 100vw; height: 100dvh; max-height: 100dvh; border: 0; border-radius: 0 }
    .large > .content { max-height: 100dvh }
    .bar { padding: 10px 8px 10px 16px }
    .bar h2 { font-size: 15px }
    .body { padding: 16px }
  }
</style>
