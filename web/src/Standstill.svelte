<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import { message, timestamp } from './api'
  import { Button } from './lib/ui'
  import { workspace as ws } from './workspace.svelte'

  type Action = { label: string; pending?: string; title?: string; choose: () => Promise<void> }
  let { what, why, meanwhile, href, passes_at, actions, label = what, report }: {
    what: string; why?: string; meanwhile: string; href?: string; passes_at?: string
    actions: Action[]; label?: string; report?: (error: string) => void
  } = $props()
  let busy = $state('')
  let error = $state('')

  async function answer(action: Action) {
    if (busy) return
    busy = action.label
    error = ''
    report?.('')
    try {
      await action.choose()
    } catch (e) {
      // Check in keeps the refusal even when another tab settled this card.
      if (report) report(message(e))
      else error = message(e)
    } finally {
      await ws.refresh()
      busy = ''
    }
  }
</script>

<div class="standstill" role="group" aria-label={label}>
  <strong>{what}</strong>
  {#if why}<p>{why}</p>{/if}
  <p class="small dim">{meanwhile}</p>
  {#if passes_at}
    <p>Passes by itself at <time datetime={passes_at}>{timestamp(passes_at, true)}</time>.</p>
  {:else}
    <div class="row wrap choices">
      {#each actions as action}
        <Button disabled={!!busy} title={action.title} onclick={() => answer(action)}>
          {busy === action.label ? action.pending ?? 'Saving…' : action.label}
        </Button>
      {/each}
    </div>
  {/if}
  {#if href}<a class="link" {href}>Open work <ArrowRight size={14}/></a>{/if}
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
</div>

<style>
  .standstill { overflow-wrap: anywhere; position: relative; z-index: 1; margin: 6px 0 }
  strong { color: var(--ink) }
  p { margin: 5px 0 }
  .choices { gap: 8px; margin: 10px 0 6px }
  .choices :global(.btn) { max-width: 100%; white-space: normal; height: auto; min-height: 34px }
  a { display: inline-flex; gap: 4px; align-items: center; min-height: 34px }
</style>
