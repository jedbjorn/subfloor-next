<script lang="ts">
  import { tick, untrack } from 'svelte'
  import Plus from '@lucide/svelte/icons/plus'
  import X from '@lucide/svelte/icons/x'
  import Dialog from './Dialog.svelte'
  import { message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { childStreams, stages } from './planView'
  import { featureLabel, streamLabel } from './references'
  import type { SplitProposal, Stream } from './planning'
  import { Button, Field, Picker } from './lib/ui'

  let { parent, proposal, close }: { parent?: Stream; proposal?: SplitProposal; close: () => void } = $props()
  let moved = $state<Record<string, string>>({})
  let moveAll = $state('')
  let rows = $state(untrack(() => proposal ? proposal.children.map(({ name, purpose, features }) => {
    const id = crypto.randomUUID()
    for (const card of features) moved[card] = id
    return { id, name, purpose }
  }) : parent ? [blank(), blank()] : [blank()]))
  let current = $derived(ws.plan.features.filter(f => f.stream_id === parent?.id))
  // Keep the preview and edits together, even across a live board update.
  let cards = $derived(proposal?.cards ?? current)
  let issue = $derived.by(() => {
    if (!proposal || !parent) return
    if (ws.stale) return ws.syncMessage
    const stream = ws.plan.streams.find(s => s.id === parent?.id)
    if (ws.project!.mode === 'solo' || stream?.name !== parent.name || stream.purpose !== parent.purpose ||
      childStreams(parent.id).length || current.length !== cards.length ||
      cards.some(f => !current.some(c => c.id === f.id && c.revision === f.revision))) {
      return 'This proposal is out of date. Open the stream to see its current features.'
    }
  })
  let unassigned = $derived(cards.filter(f => !moved[f.id]).length)
  let error = $state('')
  let busy = $state(false)
  function blank() { return { id: crypto.randomUUID(), name: '', purpose: '' } }
  async function assignAll(destination: string) {
    for (const card of cards) moved[card.id] = destination
    // Let the native change update the Picker binding before restoring its prompt.
    await tick()
    moveAll = ''
  }
  function remove(id: string) {
    rows = rows.filter(r => r.id !== id)
    for (const card of cards) if (moved[card.id] === id) delete moved[card.id]
  }
  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (busy || issue || unassigned) return
    busy = true
    try {
      const entries = rows.map(r => ({ name: r.name.trim(), purpose: r.purpose.trim() }))
      if (parent) {
        const children = entries.map((entry,i) => ({
          ...entry,
          features: cards.filter(f => moved[f.id] === rows[i].id).map(f => f.id),
        }))
        await ws.savePlan('split', { id: parent.id, children, proposal_run_id: proposal?.run })
        if (proposal) ws.navigate({ tab: 'Roadmap', stream: parent.id })
      } else {
        const stream = await ws.savePlan('streams', entries[0])
        ws.navigate({ stream })
      }
      close()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<Dialog title={proposal ? 'Preview split' : parent ? 'Split stream' : 'New stream'} close={() => { if (!busy) close() }}>
  <form class="fields" onsubmit={save} inert={busy}>
    {#if parent}
      <div>
        <h3>{#if proposal}<span class="accent">PLN draft</span>{' · '}{/if}{streamLabel(parent)}</h3>
        <p class="dim small">Move all features. The parent becomes a summary. Links and status stay intact.</p>
      </div>
    {/if}
    {#each rows as row, i (row.id)}
      <div class="group">
        <div class="row">
          <Field label={parent ? 'Child stream ' + (i + 1) : 'Stream name'} class="grow">
            <input data-focus={!proposal && i === 0 ? true : undefined} required maxlength="90" bind:value={row.name} placeholder="Stream name"
              onkeydown={e => { if (proposal && e.key === 'Enter') e.preventDefault() }}/>
          </Field>
          {#if rows.length > 2}
            <button type="button" class="icon" aria-label={'Remove stream ' + (i + 1)} onclick={() => remove(row.id)}><X size={15}/></button>
          {/if}
        </div>
        {#if proposal}
          <textarea rows="2" aria-label={'Purpose ' + (i + 1)} placeholder="Purpose and examples" bind:value={row.purpose} maxlength="512"></textarea>
        {:else}
          <input aria-label={parent ? 'Purpose ' + (i + 1) : 'Purpose'} placeholder="Purpose and examples" bind:value={row.purpose} maxlength="512"/>
        {/if}
      </div>
    {/each}
    {#if parent}
      <Button type="button" onclick={() => rows.push(blank())}><Plus size={14}/> Add child stream</Button>
      {#if cards.length}
        <div class="row wrap">
          <strong class="small grow">{#if !unassigned}All {cards.length} assigned{:else}{unassigned} of {cards.length} left{/if}</strong>
          <Picker size="sm" label="Move all features" bind:value={moveAll} onchange={e => assignAll(e.currentTarget.value)}>
            <option value="" disabled>Move all to…</option>
            {#each rows as row, i}<option value={row.id}>{row.name || 'Child ' + (i + 1)}</option>{/each}
          </Picker>
        </div>
        <div class="assign">
          {#each cards as f (f.id)}
            <label class="row">
              <span class="grow">{featureLabel(f)}{#if proposal}<small class="dim">{stages[f.status]}</small>{/if}</span>
              <Picker size="sm" label={'Move ' + featureLabel(f)} value={moved[f.id] ?? ''} required
                onchange={e => { moved[f.id] = e.currentTarget.value }}>
                <option value="">Choose…</option>
                {#each rows as row, i}<option value={row.id}>{row.name || 'Child ' + (i + 1)}</option>{/each}
              </Picker>
            </label>
          {/each}
        </div>
      {/if}
    {/if}
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
    <div class="actions">
      <Button type="button" onclick={close}>Cancel</Button>
      <Button variant="primary" type="submit" disabled={busy || !!issue || !!unassigned || rows.some(r => !r.name.trim())}>
        {parent ? 'Split stream' : 'Create stream'}
      </Button>
    </div>
  </form>
</Dialog>

<style>
  form { overflow-wrap: anywhere }
  .group { display: grid; gap: 7px; grid-template-columns: minmax(0,1fr) }
  .group .row { align-items: flex-end }
  textarea { min-height: 0 }
  .assign { display: grid; gap: 7px; overflow-wrap: anywhere }
  .assign label { font-size: 12px }
  small { display: block; font-size: 11px; font-weight: 400 }
  form :global(.picker) { width: 48% }
  @media (max-width: 440px) {
    .assign { gap: 12px }
    .assign label { align-items: stretch; flex-direction: column; gap: 4px }
    .assign :global(.picker) { width: 100% }
  }
</style>
