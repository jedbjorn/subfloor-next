<script lang="ts">
  import { onMount, type Snippet } from 'svelte'

  // The shell for a thing shown over the dimmed app: a picture, a preview. The scrim is the one
  // translucent surface. It carries no text; what sits on it (the picture, its caption, the
  // controls) is solid. In 160 ms, the content rises 8 px in 240. Escape or a click on the scrim closes.
  let { label, close, tools, children }: {
    label: string
    close: () => void
    /** Round controls in the top right corner: full screen, close. */
    tools?: Snippet
    children: Snippet
  } = $props()
  let dialog: HTMLDialogElement
  onMount(() => {
    dialog.showModal()
    return () => dialog.close()
  })
</script>

<dialog bind:this={dialog} class="overlay" aria-label={label}
  oncancel={event => { event.preventDefault(); close() }}
  onpointerdown={event => { if (event.target === dialog) { event.preventDefault(); close() } }}>
  {#if tools}<div class="tools">{@render tools()}</div>{/if}
  <div class="stage">{@render children()}</div>
</dialog>

<style>
  .overlay {
    position: fixed; inset: 0; width: 100vw; height: 100dvh; max-width: none; max-height: none; margin: 0; padding: 24px;
    border: 0; background: none; color: var(--ink); display: grid; place-items: center; overflow: auto;
  }
  .overlay::backdrop { background: var(--scrim); animation: sf-fade .16s linear both }
  .stage { animation: rise .24s var(--ease-out) both }
  .tools { position: fixed; right: 18px; top: 10px; display: flex; gap: 8px }
  .tools :global(button) {
    width: 36px; height: 36px; border-radius: 50%; border: 1px solid var(--line-2); background: var(--raised); color: var(--ink);
    box-shadow: var(--lit), var(--lift-1);
  }
  .tools :global(button:hover) { border-color: var(--dim) }
  @keyframes rise { from { opacity: 0; transform: translateY(8px) scale(.985) } to { opacity: 1; transform: none } }
  @media (prefers-reduced-motion: reduce) {
    .stage { animation: sf-fade .16s linear both }
  }
</style>
