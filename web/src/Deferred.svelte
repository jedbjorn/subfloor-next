<script lang="ts" generics="T">
  import type { Snippet } from 'svelte'
  import Dialog from './Dialog.svelte'
  import { workspace as ws } from './workspace.svelte'

  let { label, load, children, close, inline = false }: {
    label: string
    load: () => Promise<{ default: T }>
    children: Snippet<[T]>
    close?: () => void
    inline?: boolean
  } = $props()
  let attempt = $state(0)
  // A stale asset may need a fresh page. Keep the current tab alive if a
  // form, chat draft or unconfirmed submission could be lost.
  let keepTab = $derived(inline || !!close || Object.values(ws.drafts).some(d => d.prompt || d.busy) ||
    Object.keys(ws.pending).length > 0)
  let currentPage = $derived.by(() => {
    ws.route
    return location.href
  })
</script>

{#snippet notice(failed: boolean)}
  {#if failed}
    <div class="center">
      <p role="alert">Couldn’t load {label}. Check your connection and try again.</p>
      <div class="row wrap">
        <button class="btn" onclick={() => attempt++}>Try again</button>
        {#if keepTab}
          <a class="btn" href={currentPage} target="_blank" rel="noopener noreferrer">Open in new tab</a>
        {:else}
          <button class="btn" onclick={() => location.reload()}>Reload page</button>
        {/if}
      </div>
    </div>
  {:else}
    <p class={['dim', { center: !inline }]} role="status">Loading {label}…</p>
  {/if}
{/snippet}

{#snippet fallback(failed: boolean)}
  {#if close}
    <Dialog title={label} {close}>{@render notice(failed)}</Dialog>
  {:else}
    {@render notice(failed)}
  {/if}
{/snippet}

{#key attempt}
  {#await load()}
    {@render fallback(false)}
  {:then view}
    {@render children(view.default)}
  {:catch}
    {@render fallback(true)}
  {/await}
{/key}

<style>
  .center { gap: 12px }
  .row { justify-content: center }
</style>
