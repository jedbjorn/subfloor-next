<script lang="ts">
  import { Button, Card, Checkbox, GroupLabel, Picker, Status } from './lib/ui'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import Check from '@lucide/svelte/icons/check'
  import { untrack } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { matchesItem, reference, streamLabel } from './references'
  import { groupByStream, groupLabel, labelled, several } from './streamGroups'
  import { clicked } from './selection'
  import { rulingText } from './planning'
  import Dialog from './Dialog.svelte'
  import DecisionActions from './DecisionActions.svelte'
  import Markdown from './Markdown.svelte'
  import InstructionFiles from './InstructionFiles.svelte'
  import Rules from './Rules.svelte'

  let admin = $derived(ws.project!.role === 'admin')
  let busy = $state(false)
  let error = $state('')
  let query = $state('')
  let status = $state<string>(untrack(() => ws.route.feature ? 'feature' : ws.route.filter ?? ''))
  let feature = $derived(ws.plan.features.find(f => f.id === ws.route.feature))
  let preferences = $derived((ws.data!.personal_preferences ?? []).filter(item =>
    (!status || status === 'preferences') && item.body.toLowerCase().includes(query.trim().toLowerCase())))
  let hasImported = $derived(ws.data!.decisions.some(d => d.imported))
  let items = $derived(ws.data!.decisions.filter(item => {
    if (status === 'imported' ? !item.imported
      : status === 'feature' ? !item.features.some(f => f.id === ws.route.feature)
      : status && status !== item.status) return false
    return matchesItem(query, item, reference(item, 'Decision'), item.body, item.author ?? '', item.status,
      ...item.features.map(f => reference(f, 'Feature')))
  }))
  // A proposal can already have a scope before approval links it to the feature.
  let streamsOf = $derived.by(() => {
    const byFeature = new Map(ws.plan.features.map(f => [f.id, f.stream_id]))
    const found = new Map<string, Set<string>>()
    for (const d of items) {
      const streams = new Set<string>()
      if (d.stream_id) streams.add(d.stream_id)
      else for (const f of d.features) {
        const stream = byFeature.get(f.id)
        if (stream) streams.add(stream)
      }
      found.set(d.id, streams)
    }
    return found
  })
  let groups = $derived(groupByStream(items, ws.plan.streams, item => streamsOf.get(item.id)))
  let named = $derived(labelled(groups))
  function touched(id: string) {
    return ws.plan.streams.filter(s => streamsOf.get(id)?.has(s.id)).sort((a, b) => a.number - b.number).map(streamLabel).join(', ')
  }
  $effect(() => {
    const id = ws.route.decision
    if (id) document.getElementById('decision-' + id)?.scrollIntoView({ block: 'center' })
  })
  // Bulk approval is specific to the v1 import. Picks hidden by a search are never sent.
  const picked = new SvelteSet<string>()
  // In the order on screen, so a Shift-click takes the rows between two picks.
  let pickable = $derived(admin && status === 'imported'
    ? groups.flatMap(group => group.items).filter(item => item.status === 'proposed')
    : [])
  let chosen = $derived(pickable.filter(item => picked.has(item.id)))
  let anchor: string | undefined
  let confirming = $state(false)
  let done = $state('')
  let everything = $state<HTMLInputElement>()
  $effect(() => { if (everything) everything.indeterminate = chosen.length > 0 && chosen.length < pickable.length })
  function pickAll(on: boolean) {
    for (const item of pickable) on ? picked.add(item.id) : picked.delete(item.id)
    anchor = undefined
  }
  function pick(id: string, e: MouseEvent) {
    const on = (e.currentTarget as HTMLInputElement).checked
    for (const one of clicked(pickable.map(item => item.id), anchor, id, e.shiftKey)) on ? picked.add(one) : picked.delete(one)
    anchor = id
    done = ''
  }
  async function acceptChosen() {
    if (busy || !chosen.length) return
    busy = true
    error = ''
    try {
      const result = await api<{ accepted: string[]; skipped: unknown[] }>(
        '/projects/' + ws.project!.id + '/decisions/accept', { ids: chosen.map(item => item.id) })
      const left = result.skipped.length
      done = 'Accepted ' + result.accepted.length + '.' + (left ? ' ' + left + ' skipped.' : '')
      picked.clear()
      confirming = false
      void ws.refresh()
    } catch (e) {
      error = message(e)
      confirming = false
    } finally { busy = false }
  }
</script>

<WorkspacePage title="Decisions" search="Search decisions" bind:query>
  {#snippet filters()}
    <Picker label="Decision status" bind:value={status}>
      <option value="">All items</option>
      <option value="active">Active decisions</option>
      <option value="proposed">Proposed</option>
      {#if hasImported || status === 'imported'}<option value="imported">Imported from v1</option>{/if}
      {#if ws.route.feature}<option value="feature">{feature ? reference(feature, 'Feature') : 'Feature decisions'}</option>{/if}
      <option value="preferences">My preferences</option>
    </Picker>
  {/snippet}
  <Rules/>
  <InstructionFiles/>
  {#if preferences.length || (admin && items.some(item => item.status === 'active'))}
    <p class="page-note">Feedback is optional. Reject retires the item immediately.</p>
  {/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if done}<p class="good" role="status">{done}</p>{/if}
  {#if pickable.length > 1}
    <Card class="bulk row wrap">
      <Checkbox bind:element={everything} checked={chosen.length === pickable.length}
        onchange={e => pickAll(e.currentTarget.checked)}>
        {chosen.length ? chosen.length + ' of ' + pickable.length + ' selected' : 'Select all ' + pickable.length + ' proposed'}
      </Checkbox>
      <span class="grow"></span>
      {#if chosen.length}
        <button class="link" onclick={() => pickAll(false)}>Clear</button>
        <Button variant="primary" size="sm" disabled={busy} onclick={() => confirming = true}><Check size={14}/> Accept {chosen.length}</Button>
      {/if}
    </Card>
  {/if}
  {#if preferences.length}
    <section class="group" aria-label="My preferences">
      <GroupLabel as="h2" count={preferences.length}>My preferences · Private across projects</GroupLabel>
      {#each preferences as item (item.id)}
        <Card as="article" pad id={'preference-' + item.id}>
          <div class="row wrap">
            <p class="grow preference">{item.body}</p>
            <DecisionActions {item}/>
          </div>
        </Card>
      {/each}
    </section>
  {/if}
  {#each groups as group (group.key)}
    <div class="group" role={named ? 'group' : undefined} aria-labelledby={named ? 'group-' + group.key : undefined}>
      {#if named}
        <GroupLabel as="h2" id={'group-' + group.key} count={group.items.length} title={group.stream?.purpose || undefined}>{groupLabel(group)}</GroupLabel>
      {/if}
      {#each group.items as item (item.id)}
        <Card as="article" pad class={{ selected: item.id === ws.route.decision }} id={'decision-' + item.id}>
          <div class="row wrap meta">
            {#if item.status === 'proposed' && pickable.length > 1}
              <Checkbox aria-label={'Select ' + reference(item, 'Decision')} checked={picked.has(item.id)} onclick={e => pick(item.id, e)}/>
            {/if}
            {#if item.status === 'proposed'}<Status state="waiting" label="Proposed" size="dense" written/>
            {:else if !item.later}<Status state="done" label="Active" size="dense" written/>{/if}
            {#if item.later}<Status state="waiting" label="Later" size="dense" written/>{/if}
            {#if item.memory && !item.features.length}<span>Project</span>{/if}
            {#if item.imported}<span>From v1</span>
            {:else if item.author}
              <span class="truncate">{item.author}</span>
              {#if item.accepted_by}<span class="truncate">accepted by {item.accepted_by}</span>{/if}
            {/if}
            <time title={timestamp(item.created_at, true)}>{timestamp(item.created_at)}</time>
            <span class="grow"></span>
            {#if admin}<DecisionActions {item}/>{/if}
          </div>
          <h3>{reference(item.memory ? { number: item.number, title: item.body } : item, 'Decision')}</h3>
          {#if group.key === several}<p class="dim small">{touched(item.id)}</p>{/if}
          {#if item.features.length}<p class="dim small">{item.features.map(f => reference(f, 'Feature')).join(', ')}</p>{/if}
          {#if item.status === 'proposed' && item.replaces.length}
            <p class="dim small">Replaces {item.replaces.map(d => reference(d, 'Decision')).join(', ')}</p>
          {/if}
          {const text = $derived(!item.memory && rulingText(item))}
          {#if text}<Markdown {text}/>{/if}
        </Card>
      {/each}
    </div>
  {/each}
  {#if !preferences.length && !items.length}
    {#if query.trim() || status}
      <p class="empty" role="status">No matching items.</p>
    {:else}
      <div class="empty">
        <BookCheck size={32} class="accent"/>
        <h2>No decisions or preferences yet</h2>
      </div>
    {/if}
  {/if}
</WorkspacePage>

{#if confirming}
  <Dialog title={'Accept ' + chosen.length + ' decisions?'} close={() => confirming = false}>
    <div class="fields">
      <p>Agents may receive these decisions.</p>
      {#if chosen.some(item => item.imported)}<p class="dim">The v1 import can’t be undone afterward.</p>{/if}
      <div class="actions">
        <Button data-focus onclick={() => confirming = false}>Cancel</Button>
        <Button variant="primary" disabled={busy} onclick={acceptChosen}>Accept {chosen.length}</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .fields { overflow-wrap: anywhere }
  .group + .group { margin-top: calc(var(--section-gap) + 6px) }
  .group :global(.group-label) { margin: 10px 0 12px }
  :global(.record.selected) { border-color: var(--accent) }
  /* The bar of a bulk selection rides above the list as it scrolls: raised, like anything that floats. */
  :global(.surface.bulk) { position: sticky; top: calc(-1 * var(--section-gap)); z-index: 2; margin-bottom: 12px; padding: 8px 14px; gap: 12px; font-size: 13px; background: var(--raised) }
  .meta { color: var(--dim); font-size: 12px; gap: 12px }
  .preference { flex-basis: 18rem; font-size: 14px; white-space: pre-wrap; overflow-wrap: anywhere }
</style>
