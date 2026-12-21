<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import X from '@lucide/svelte/icons/x'

  let { title, close, children, large = false, drawer = false, actions, footer }: {
    title: string; close: () => void; children: Snippet; large?: boolean; drawer?: boolean | 'left'; actions?: Snippet; footer?: Snippet
  } = $props()
  let dialog: HTMLDialogElement
  onMount(() => {
    const previous = document.activeElement
    dialog.showModal()
    dialog.querySelector<HTMLElement>('[data-focus]')?.focus()
    return () => {
      dialog.close()
      // Removal can happen before native focus restoration.
      if (drawer && previous instanceof HTMLElement && document.activeElement === document.body) previous.focus()
    }
  })
</script>

<dialog bind:this={dialog} aria-label={title} class={{large, drawer: !!drawer, left: drawer === 'left'}}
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
      {@render actions?.()}
      <button class="icon" onclick={close} aria-label="Close" title="Close (Esc)"><X size={18}/></button>
    </div>
    <div class="body">{@render children()}</div>
    {@render footer?.()}
  </div>
</dialog>

<style>
  dialog {
    padding: 0;
    border-radius: 14px;
    background: var(--panel);
    border: 1px solid var(--edge);
    box-shadow: var(--shadow);
    width: min(520px, 94vw);
    max-height: 92dvh;
  }
  dialog::backdrop { background: #07070ab8 }
  dialog.large { width: min(1500px,96vw); height: 92dvh }
  .content { display: flex; flex-direction: column; max-height: calc(92dvh - 2px); height: 100% }
  .bar { padding: 12px 14px 12px 22px; border-bottom: 1px solid var(--line); flex: none }
  .body { flex: 1; padding: 22px; overflow: auto }
  .large > .content > .body { padding: 0; background: var(--canvas) }
  dialog.drawer {
    margin: 0 0 0 auto; border: 0; border-left: 1px solid var(--edge); border-radius: 0;
    background: var(--bg); color: var(--ink); width: min(var(--drawer-width),100vw); max-width: 100vw;
    height: 100dvh; max-height: 100dvh;
  }
  dialog.drawer.left { margin: 0 auto 0 0; border-left: none; border-right: 1px solid var(--edge) }
  .drawer::backdrop { background: rgb(5 6 8 / .34) }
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
