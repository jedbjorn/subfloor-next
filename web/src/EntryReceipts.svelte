<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, message, timestamp, type EntryReceipt } from './api'
  import { Button } from './lib/ui'
  import { receiptActions, receiptReads, receiptsTitle } from './entries'
  import { streamLabel } from './references'
  import { workspace as ws } from './workspace.svelte'
  import EntryOpen from './EntryOpen.svelte'

  // What the engine did to the person's entries, or a clean-up with the planner, for them to
  // ignore, view or edit. Under a reply it is one closed line; Decisions lists every one of the last 30 days. Each action is named in
  // plain words with the current text, Edit and Undo. Undo is the person's own edit in one click.
  let { receipts, listed = false, stream, show }: {
    receipts: EntryReceipt[]
    /** On Decisions: every receipt shown, each with its time. */
    listed?: boolean
    /** The stream of the chat they show in. */
    stream?: string | null
    /** On Decisions: open another entry in the page's own list. */
    show?: (entry: string, retired: boolean) => void
  } = $props()
  let open = $state(false)
  let busy = $state('')
  let error = $state('')
  const editing = new SvelteSet<string>()

  async function undo(receipt: EntryReceipt) {
    if (busy) return
    busy = receipt.id
    error = ''
    try {
      await api('/entries/receipts/' + receipt.id + '/undo', {})
      await ws.refresh()
    } catch (e) { error = message(e) } finally { busy = '' }
  }
  const toggle = (id: string) => editing.has(id) ? editing.delete(id) : editing.add(id)
</script>

{#snippet edit(id: string, label = 'Edit')}
  <button class="link" aria-expanded={editing.has(id)} onclick={() => toggle(id)}>{label}</button>
{/snippet}

<div class="small changes" role="group" aria-label={listed ? 'Recent changes' : receipts[0].clean_up ? 'Clean-up' : 'Engine changes'}>
  {#if !listed}
    <button class="link head" aria-expanded={open} onclick={() => open = !open}>
      {receiptsTitle(receipts)}<ChevronDown size={13} class={{ turned: open }}/>
    </button>
  {/if}
  {#if listed || open}
    <ul>
      {#each receipts as receipt (receipt.id)}
        {const told = $derived(receiptReads(receipt))}
        {const actions = $derived(receiptActions(receipt))}
        <li class={{ undone: receipt.undone }}>
          <div class="row wrap">
            <span class="reads">{told.reads}{#if told.line}: “{told.line}”{/if}</span>
            {#if listed}<time class="dim" datetime={receipt.at} title={timestamp(receipt.at, true)}>{timestamp(receipt.at)}</time>{/if}
            {#if receipt.undone}<span class="dim">Undone</span>{/if}
            {#if receipt.action !== 'distilled' && actions.edit[0]}{@render edit(actions.edit[0].id)}{/if}
            {#if actions.undo}
              <Button size="sm" disabled={!!busy || ws.stale} onclick={() => undo(receipt)}>{actions.undo}</Button>
            {/if}
          </div>
          {#if receipt.action === 'distilled'}
            <ul class="lines">
              {#each actions.edit as line (line.id)}
                <li>
                  <div class="row wrap">
                    <span class="reads">“{line.body}”</span>
                    <span class="dim">{line.stream ? streamLabel(line.stream) : 'Whole project'}{line.current ? '' : ' · No longer in force'}</span>
                    {@render edit(line.id)}
                  </div>
                  {#if editing.has(line.id)}<div class="opened"><EntryOpen id={line.id} {stream} {show}/></div>{/if}
                </li>
              {/each}
            </ul>
          {:else if actions.edit[0] && editing.has(actions.edit[0].id)}
            <div class="opened"><EntryOpen id={actions.edit[0].id} {stream} {show}/></div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
</div>

<style>
  .changes { display: grid; gap: 6px; min-width: 0; overflow-wrap: anywhere }
  .head { justify-self: start; color: var(--dim); font-weight: 420; white-space: normal; text-align: left }
  .head :global(svg) { flex: none; transition: transform .15s }
  .head :global(svg.turned) { transform: rotate(180deg) }
  ul { margin: 0; padding: 0; list-style: none; display: grid; gap: 8px }
  li { display: grid; gap: 6px; min-width: 0 }
  .row { gap: 4px 12px }
  .reads { flex: 1 1 16rem; min-width: 0 }
  .undone .reads { color: var(--dim) }
  .lines { margin-left: 14px }
  .opened { padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--canvas) }
  @media (prefers-reduced-motion: reduce) { .head :global(svg) { transition: none } }
</style>
