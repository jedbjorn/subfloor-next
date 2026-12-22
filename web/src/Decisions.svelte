<script lang="ts">
  import { Button, Card, Checkbox, Field, GroupLabel, Status } from './lib/ui'
  import Plus from '@lucide/svelte/icons/plus'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import Check from '@lucide/svelte/icons/check'
  import { untrack } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, message, timestamp, type Decision } from './api'
  import { workspace as ws } from './workspace.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { matchesItem, reference, streamLabel } from './references'
  import { groupByStream, groupLabel, labelled, several } from './streamGroups'
  import { clicked } from './selection'
  import { rulingText } from './planning'
  import Dialog from './Dialog.svelte'
  import DecisionActions from './DecisionActions.svelte'
  import { decisionDetails } from './records'
  import Markdown from './Markdown.svelte'

  let admin = $derived(ws.project!.role === 'admin')
  let query = $state('')
  let status = $state(untrack(() => ws.route.filter ?? ''))
  let hasImported = $derived(ws.data!.decisions.some(d => d.imported))
  let items = $derived(ws.data!.decisions.filter(item =>
    (!status || (status === 'imported' ? item.imported : item.status === status)) && matchesItem(query, item,
      reference(item, 'Decision'), item.body, item.author, item.status, item.previous?.title)))
  // A decision sits with the stream it was filed under, else with those of the features that
  // link it: one stream, several, or none.
  // Inside a group the newest is first, as the server lists them.
  let streamsOf = $derived.by(() => {
    const found = new Map<string, Set<string>>()
    for (const f of ws.plan.features) if (f.stream_id) for (const id of f.decisions) {
      found.set(id, (found.get(id) ?? new Set()).add(f.stream_id))
    }
    for (const d of ws.data!.decisions) if (d.stream_id) found.set(d.id, new Set([d.stream_id]))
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
  // Only proposals can be accepted. Picks that a filter hides are never sent.
  const picked = new SvelteSet<string>()
  // In the order on screen, so a Shift-click takes the rows between two picks.
  let pickable = $derived(admin ? groups.flatMap(group => group.items).filter(item => item.status === 'proposed') : [])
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
      done = 'Accepted ' + result.accepted.length + '.' + (left ? ' ' + left + ' no longer pending.' : '')
      picked.clear()
      confirming = false
      void ws.refresh()
    } catch (e) {
      error = message(e)
      confirming = false
    } finally { busy = false }
  }
  // What shells submitted here for you: how much was noted without asking, and what you undid.
  type Undone = { id: string; number: number; title: string; body: string; undone_at: string }
  type Tally = { noted: number; submitted: number; undone: number; by_hand: number; undone_decisions: Undone[] }
  let tally = $state.raw<Tally>()
  $effect(() => {
    ws.receivedAt
    const controller = new AbortController()
    api<Tally>('/projects/' + ws.project!.id + '/decisions/record', undefined, controller.signal)
      .then(result => tally = result).catch(() => {})
    return () => controller.abort()
  })
  let undone = $derived((tally?.undone_decisions ?? []).filter(d => matchesItem(query, d, reference(d, 'Decision'), d.body)))
  let filing = $state<Decision>()
  let stream = $state('')
  function move(item: Decision) {
    filing = item
    stream = item.stream_id ?? ''
    error = ''
  }
  async function saveStream(e: SubmitEvent) {
    e.preventDefault()
    if (busy || !filing) return
    busy = true
    try {
      await api('/decisions/' + filing.id + '/stream', { stream_id: stream || null })
      filing = undefined
      void ws.refresh()
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
  let modal = $state(false)
  let prior = $state<Decision>()
  let accepting = $state<Decision>()
  let predecessor = $derived(prior ?? accepting?.previous)
  let outdated = $derived(accepting && !ws.data?.decisions.some(d => d.id === accepting?.id && d.status === 'proposed'))
  let body = $state('')
  let busy = $state(false)
  let error = $state('')
  function edit(previous?: Decision, proposal?: Decision) {
    prior = previous
    accepting = proposal
    error = ''
    modal = true
    body = proposal?.body ?? previous?.body ?? ''
  }
  async function submit(e: SubmitEvent) {
    e.preventDefault()
    if (busy || outdated) return
    busy = true
    try {
      if (accepting) await api('/decisions/' + accepting.id + '/accept', {})
      else await api('/projects/' + ws.project!.id + '/decisions', { body: body.trim(), supersedes: prior?.id })
      modal = false
      query = ''
      status = ''
      void ws.refresh()
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

<WorkspacePage title="Decisions" search="Search decisions" bind:query>
  {#snippet filters()}
    <select aria-label="Decision status" bind:value={status}>
      <option value="">All decisions</option>
      <option value="active">Active</option>
      <option value="proposed">Proposed</option>
      {#if hasImported || status === 'imported'}<option value="imported">Imported from v1</option>{/if}
      {#if tally?.undone || status === 'undone'}<option value="undone">Undone</option>{/if}
    </select>
  {/snippet}
  {#snippet actions()}
    <Button variant="primary" onclick={() => edit()}><Plus size={16}/> {admin ? 'New decision' : 'Propose decision'}</Button>
  {/snippet}
  <p class="page-note">
    {ws.project!.name} · {admin ? 'Your decisions take effect immediately.' : 'An admin must accept your proposals.'}
  </p>
  {#if tally?.submitted}
    <p class="small dim tally">Noted without asking: {tally.noted} of {tally.submitted}{tally.undone ? ' · ' + tally.undone + ' undone' : ''}{tally.by_hand ? ' · ' + tally.by_hand + ' added by hand' : ''}</p>
  {/if}
  {#if error && !modal && !filing}<p class="alert" role="alert">{error}</p>{/if}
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
  {#if status === 'undone'}
    {#each undone as item (item.id)}
      <Card as="article" pad>
        <div class="row wrap meta"><span>Undone</span><time title={timestamp(item.undone_at, true)}>{timestamp(item.undone_at)}</time></div>
        <h3>{reference(item, 'Decision')}</h3>
        {const text = $derived(rulingText(item))}
        {#if text}<Markdown {text}/>{/if}
      </Card>
    {/each}
  {/if}
  {#each groups as group (group.key)}
    <div class="group" role={named ? 'group' : undefined} aria-labelledby={named ? 'group-' + group.key : undefined}>
      {#if named}
        <GroupLabel as="h2" id={'group-' + group.key} count={group.items.length} title={group.stream?.purpose || undefined}>{groupLabel(group)}</GroupLabel>
      {/if}
      {#each group.items as item (item.id)}
        <Card as="article" pad class={{ selected: item.id === ws.route.decision }} id={'decision-' + item.id}>
          <div class="row wrap meta">
            {#if admin && item.status === 'proposed' && pickable.length > 1}
              <Checkbox aria-label={'Select ' + reference(item, 'Decision')} checked={picked.has(item.id)} onclick={e => pick(item.id, e)}/>
            {/if}
            <Status state={item.status === 'active' ? 'done' : 'waiting'} label={item.status === 'active' ? 'Active' : 'Proposed'} size="dense" written/>
            <span class="truncate">{item.author}</span>
            <time title={timestamp(item.created_at, true)}>{timestamp(item.created_at)}</time>
            {#if item.submission?.can_undo}<span>Noted for you</span>{/if}
            <span class="grow"></span>
            {#if admin && ws.plan.streams.length}<button class="link" aria-label={'Move Decision #' + item.number} onclick={() => move(item)}>Move</button>{/if}
            {#if admin && item.submission && (item.submission.can_undo || item.submission.waiting)}
              <DecisionActions id={item.id} name={'Decision #' + item.number} decision={item.submission}/>
            {/if}
            {#if item.status === 'active'}
              <button class="link" onclick={() => edit(item)}>{admin ? 'Supersede' : 'Propose replacement'}</button>
            {:else if admin && !item.submission?.waiting}
              <Button size="sm" onclick={() => edit(ws.data!.decisions.find(d => d.id === item.supersedes), item)}><Check size={14}/> Accept</Button>
            {/if}
          </div>
          <h3>{reference(item, 'Decision')}</h3>
          {#if group.key === several}<p class="dim small">{touched(item.id)}</p>{/if}
          {#if item.previous}
            <p class="dim small">Replaces {reference(item.previous, 'Decision')}</p>
          {/if}
          {const text = $derived(rulingText(item))}
          {#if text}<Markdown {text}/>{/if}
          {#if item.submission}
            <details class="small dim">
              <summary>Details</summary>
              {#if item.submission.words}<p>You said: “{item.submission.words}”</p>{/if}
              <p>{decisionDetails(item.submission)}</p>
            </details>
          {/if}
        </Card>
      {/each}
    </div>
  {:else}
    {#if status === 'undone' && undone.length}{:else if query.trim() || status}
      <p class="empty" role="status">No matching decisions.</p>
    {:else}
      <div class="empty">
        <BookCheck size={32} class="accent"/>
        <h2>No decisions yet</h2>
      </div>
    {/if}
  {/each}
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

{#if filing}
  <Dialog title={'Move Decision #' + filing.number} close={() => filing = undefined}>
    <form class="fields" onsubmit={saveStream}>
      <Field label="Stream">
        <select data-focus bind:value={stream}>
          <option value="">None</option>
          {#each [...ws.plan.streams].sort((a, b) => a.number - b.number) as s (s.id)}<option value={s.id}>{streamLabel(s)}</option>{/each}
        </select>
      </Field>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={() => filing = undefined}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy || stream === (filing.stream_id ?? '')}>Move</Button>
      </div>
    </form>
  </Dialog>
{/if}

{#if modal}
  <Dialog title={accepting ? 'Accept decision' : prior ? 'Replace decision' : admin ? 'New decision' : 'Propose decision'} close={() => modal = false}>
    <form class="fields" onsubmit={submit}>
      {#if predecessor}
        <div>
          <h3>Replaces {reference(predecessor, 'Decision')}</h3>
          {#if prior && prior.body !== prior.title}<p class="original">{prior.body}</p>{/if}
        </div>
      {/if}
      {#if prior || accepting?.supersedes}
        <p class="small dim">Publishing updates linked features and archives competing proposals.</p>
      {/if}
      {#if accepting}
        <h3>{reference(accepting, 'Decision')}</h3>
        {const text = $derived(rulingText(accepting))}
        {#if text}<Markdown {text}/>{/if}
      {:else}
        <Field label="Decision">
          <textarea data-focus required rows="6" placeholder="What did you decide and why?" bind:value={body}></textarea>
          <small>Markdown supported</small>
        </Field>
      {/if}
      {#if outdated}<p class="alert" role="alert">This proposal is no longer pending.</p>
      {:else if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={() => modal = false}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy || !!outdated || !body.trim()}>
          {accepting ? 'Accept decision' : admin ? 'Publish decision' : 'Submit proposal'}
        </Button>
      </div>
    </form>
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
  .tally { margin: -6px 0 12px; font-variant-numeric: tabular-nums }
  details { margin-top: 8px }
  summary { cursor: pointer; width: fit-content }
  details p { margin-top: 4px; overflow-wrap: anywhere }
  .original { margin-top: 6px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--dim); font-size: 13px }
</style>
