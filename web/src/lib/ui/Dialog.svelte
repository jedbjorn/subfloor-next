<script lang="ts">
  import { onMount, tick, type Snippet } from 'svelte'
  import X from '@lucide/svelte/icons/x'

  // `middle`: tools that stand in the middle of the title bar, between the title and the actions.
  // `heading`: title and its indicators, when a plain title is not enough.
  let { title, close, children, wide = false, large = false, drawer = false, actions, footer, heading, middle, preview = false }: {
    preview?: boolean
    title: string; close: () => void; children: Snippet; wide?: boolean; large?: boolean; drawer?: boolean | 'left'; actions?: Snippet; footer?: Snippet; heading?: Snippet; middle?: Snippet
  } = $props()
  let dialog: HTMLDialogElement
  let opener: Element | null
  let out = $state(false)
  let going = false
  let leaving: ReturnType<typeof setTimeout> | undefined
  export async function leave() {
    if (!drawer) return close()
    if (going) return
    going = true
    out = false
    // Release the page now. Only the drawer's picture stays for the slide back.
    if (drawer === true) {
      closeModal()
      return close()
    }
    await tick()
    leaving = setTimeout(close, parseFloat(getComputedStyle(dialog).transitionDuration) * 1000)
  }
  function openModal() {
    opener = document.activeElement
    dialog.showModal()
    arrive()
    dialog.querySelector<HTMLElement>('[data-focus]')?.focus()
  }
  function closeModal() {
    if (!dialog.open) return
    dialog.close()
    // Removal can happen before native focus restoration.
    if (opener instanceof HTMLElement && document.activeElement === document.body) opener.focus()
  }
  // Keep the DOM only while the browser is still painting the closed modal.
  function keepPainted(element: HTMLElement) {
    if (drawer !== true || !going) return {}
    const overlay = element.getAnimations().find(
      animation => animation instanceof CSSTransition && animation.transitionProperty === 'overlay')
    const duration = overlay?.effect?.getComputedTiming().endTime
    return typeof duration === 'number' ? { duration } : {}
  }
  function reopen(element: HTMLDialogElement) {
    // Svelte can reuse the outgoing block if its opener is clicked mid-slide.
    if (drawer === true && going && !element.open) {
      going = false
      openModal()
    }
    return {}
  }
  function arrive() {
    if (!drawer) return
    // The closed position is drawn first, so the way in has a start.
    void dialog.offsetWidth
    out = true
  }
  // WebKit's search box keeps Escape to clear itself, even with nothing to clear.
  function escape(event: KeyboardEvent) {
    const box = event.target as HTMLInputElement
    if (event.key !== 'Escape' || event.isComposing || box.type !== 'search' || box.value || box.closest('dialog') !== dialog) return
    event.preventDefault()
    void leave()
  }
  onMount(() => {
    const previous = document.activeElement
    // Hover should leave the caret in the composer. Opening a native
    // modal (or calling show()) would move focus into this drawer.
    if (preview) {
      dialog.open = true
      arrive()
      let timeout: ReturnType<typeof setTimeout>
      const outside = (e: Event) => !dialog.contains(e.target as Node)
      const dismiss = (e: Event) => { if (outside(e)) void leave() }
      const away = (e: PointerEvent) => {
        clearTimeout(timeout)
        if (outside(e) && !dialog.contains(document.activeElement)) timeout = setTimeout(leave, 270)
      }
      const key = (e: KeyboardEvent) => {
        if (e.key !== 'Escape' || e.isComposing || document.querySelector('dialog:modal')) return
        e.preventDefault()
        e.stopPropagation()
        void leave()
      }
      document.addEventListener('keydown', key, true)
      document.addEventListener('pointerdown', dismiss, true)
      document.addEventListener('pointerover', away)
      document.addEventListener('focusin', dismiss)
      return () => {
        clearTimeout(timeout)
        clearTimeout(leaving)
        document.removeEventListener('keydown', key, true)
        document.removeEventListener('pointerdown', dismiss, true)
        document.removeEventListener('pointerover', away)
        document.removeEventListener('focusin', dismiss)
        dialog.close()
        if (document.activeElement === document.body && previous instanceof HTMLElement) previous.focus({preventScroll: true})
      }
    }
    openModal()
    return () => {
      clearTimeout(leaving)
      closeModal()
    }
  })
</script>

<dialog bind:this={dialog} aria-label={title} class={{wide, large, drawer: !!drawer, left: drawer === 'left', preview, out}}
  in:reopen|global out:keepPainted|global
  onkeydown={escape}
  oncancel={(event) => { event.preventDefault(); void leave() }}
  onpointerdown={(event) => {
    if (event.target === dialog) {
      event.preventDefault()
      void leave()
    }
  }}>
  <div class="content">
    <div class="bar row">
      {#if heading}
        {@render heading()}
      {:else}
        <h2 class="grow truncate" title={title}>{title}</h2>
      {/if}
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
  <button class="icon" type="button" onclick={leave} aria-label="Close" title="Close (Esc)"><X size={18}/></button>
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
  dialog.wide { width: min(660px, 94vw) }
  dialog.large { width: min(1500px,96vw); height: 92dvh }
  .content { display: flex; flex-direction: column; max-height: calc(92dvh - 2px); height: 100% }
  .bar { padding: 12px 14px 12px 22px; border-bottom: 1px solid var(--line); flex: none }
  /* The buttons keep their width: it is the title that gives way to the tools. */
  .end { justify-content: flex-end; min-width: max-content }
  .body { flex: 1; padding: 22px; overflow: auto }
  /* What a footer holds: a message, then the buttons. */
  .content > :global(.actions) { flex: none; padding: 12px 18px; border-top: 1px solid var(--line) }
  .content > :global(p) { flex: none; padding: 6px 18px 0 }
  .large > .content > .body { padding: 0; background: var(--canvas) }
  dialog.drawer {
    margin: 0 0 0 auto; border: 0; border-left: 1px solid var(--edge); border-radius: 0;
    background: var(--bg); color: var(--ink); width: min(var(--drawer-width),100vw); max-width: 100vw;
    height: 100dvh; max-height: 100dvh;
    transform: translateX(100%); transition: transform var(--slide-close); animation: none;
  }
  dialog.drawer.left {
    margin: 0 auto 0 0; border-left: none; border-right: 1px solid var(--edge);
    transform: translateX(-100%);
  }
  dialog.drawer[open].out { transform: none; transition: transform var(--slide-open) }
  dialog.drawer::backdrop {
    /* A drawer leaves the page readable beside it: a lighter scrim. */
    background: color-mix(in srgb, var(--scrim) 46%, transparent);
    opacity: 0; transition: opacity var(--slide-close); animation: none;
  }
  dialog.drawer[open].out::backdrop { opacity: 1; transition: opacity var(--slide-open) }
  dialog.drawer:not(.left, [open]) {
    pointer-events: none;
    transition: transform var(--slide-close), display var(--slide-close) allow-discrete, overlay var(--slide-close) allow-discrete;
  }
  dialog.drawer:not(.left, [open])::backdrop {
    pointer-events: none;
    transition: opacity var(--slide-close), display var(--slide-close) allow-discrete, overlay var(--slide-close) allow-discrete;
  }
  dialog.drawer.preview {
    position: fixed; inset: var(--header-height) auto 0 0; z-index: 6;
    height: calc(100dvh - var(--header-height));
  }
  .drawer > .content { max-height: 100dvh }
  .drawer > .content > .body { overscroll-behavior: contain; padding-bottom: max(24px,env(safe-area-inset-bottom)) }
  @media (prefers-reduced-motion: reduce) {
    dialog.drawer, dialog.drawer[open].out, dialog.drawer:not(.left, [open]),
    dialog.drawer::backdrop, dialog.drawer[open].out::backdrop, dialog.drawer:not(.left, [open])::backdrop { transition: none }
  }
  @media (max-width: 600px) {
    dialog.large { width: 100vw; max-width: 100vw; height: 100dvh; max-height: 100dvh; border: 0; border-radius: 0 }
    .large > .content { max-height: 100dvh }
    .bar { padding: 10px 8px 10px 16px }
    .bar h2 { font-size: 15px }
    .body { padding: 16px }
  }
  @media (max-width: 400px) { .content > :global(.actions) { padding: 10px 12px; gap: 6px } }
</style>
