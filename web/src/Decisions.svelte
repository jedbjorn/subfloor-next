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
  import { matchesItem, reference, streamLabel, type ItemRef } from './references'
  import { groupByStream, groupLabel, labelled, several } from './streamGroups'
  import { clicked } from './selection'
  import { rulingText } from './planning'
  import Dialog from './Dialog.svelte'
  import DecisionActions from './DecisionActions.svelte'
  import Deferred from './Deferred.svelte'
  import { store, stored } from './storage'
  import DecisionFiling from './DecisionFiling.svelte'
  import { decisionDetails } from './records'
  import Markdown from './Markdown.svelte'
  import InstructionFiles from './InstructionFiles.svelte'
  import Rules from './Rules.svelte'

  let admin = $derived(ws.project!.role === 'admin')
  let reviewing = $state<{ proposal?: string }>()
  // Like stars, this reminder belongs to this user on this device. Opening a
  // single proposal in chat doesn't count as looking over the project.
  const reviewKey = 'sf-decision-review/' + ws.data!.user + '/' + ws.project!.id
  let reviewed = $state(stored<number>(reviewKey, 0))
  let due = $derived(ws.data!.decisions.filter(d => d.status === 'active' && d.number > reviewed).length >= 20)
  function opened(number: number) {
    reviewed = Math.max(reviewed, number)
    store(reviewKey, reviewed)
  }
  let query = $state('')
  let status = $state(untrack(() => ws.route.filter ?? ''))
  let hasImported = $derived(ws.data!.decisions.some(d => d.imported))
  let items = $derived(ws.data!.decisions.filter(item =>
    (!status || (status === 'imported' ? item.imported : status === 'later' ? item.later : item.status === status)) && matchesItem(query, item,
      reference(item, 'Decision'), item.body, item.author ?? '', item.status, item.later ? 'later' : '',
      ...item.replaces.map(d => d.title), ...item.features.map(f => reference(f, 'Feature')))))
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
  let pickable = $derived(admin ? groups.flatMap(group => group.items).filter(item => item.status === 'proposed' && !item.submission?.review?.length) : [])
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
  let filing = $state.raw<Decision>()
  let stream = $state('')
  let later = $state(false)
  let links = $state<string[]>([])
  // Those it is linked to first, as they were when the dialog opened.
  let choices = $state.raw<ItemRef[]>([])
  function file(item: Decision) {
    filing = item
    stream = item.stream_id ?? ''
    later = item.later
    links = item.features.map(f => f.id)
    const linked = new Set(links)
    choices = [...item.features, ...ws.plan.features.filter(f => !linked.has(f.id) && f.status !== 'retired')]
    error = ''
  }
  async function saveFiling(e: SubmitEvent) {
    e.preventDefault()
    if (busy || !filing) return
    busy = true
    try {
      await api('/decisions/' + filing.id + '/filing', { stream_id: stream || null, features: links, later })
      filing = undefined
      void ws.refresh()
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
  let modal = $state(false)
  let prior = $state<Decision>()
  let accepting = $state<Decision>()
  let replaced = $derived(accepting?.replaces ?? (prior ? [prior] : []))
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
      {#if status === 'later' || ws.data!.decisions.some(d => d.later)}<option value="later">Later</option>{/if}
      {#if hasImported || status === 'imported'}<option value="imported">Imported from v1</option>{/if}
      {#if tally?.undone || status === 'undone'}<option value="undone">Undone</option>{/if}
    </select>
  {/snippet}
  {#snippet actions()}
    <Button variant="primary" onclick={() => edit()}><Plus size={16}/> {admin ? 'New decision' : 'Propose decision'}</Button>
  {/snippet}
  <Rules/>
  <InstructionFiles/>
  <div class="page-note row wrap">
    <span>{ws.project!.name} · {admin ? 'Your decisions take effect immediately.' : 'An admin must accept your proposals.'}</span>
    {#if admin}
      <span class="grow"></span>
      {#if due}<span>20 or more new decisions. Check for overlap.</span>{/if}
      <Button size="sm" disabled={ws.stale} onclick={() => reviewing = {}}>Review decisions</Button>
    {/if}
  </div>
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
            {#if admin && item.status === 'proposed' && !item.submission?.review?.length && pickable.length > 1}
              <Checkbox aria-label={'Select ' + reference(item, 'Decision')} checked={picked.has(item.id)} onclick={e => pick(item.id, e)}/>
            {/if}
            {#if item.status === 'proposed'}<Status state="waiting" label="Proposed" size="dense" written/>
            {:else if !item.later}<Status state="done" label="Active" size="dense" written/>{/if}
            {#if item.later}<Status state="waiting" label="Later" size="dense" written/>{/if}
            {#if item.imported}<span>From v1</span>
            {:else if item.author}
              <span class="truncate">{item.author}</span>
              {#if item.accepted_by}<span class="truncate">accepted by {item.accepted_by}</span>{/if}
            {/if}
            <time title={timestamp(item.created_at, true)}>{timestamp(item.created_at)}</time>
            {#if item.submission?.can_undo}<span>Noted for you</span>{/if}
            <span class="grow"></span>
            {#if admin}<button class="link" aria-label={'Filing of Decision #' + item.number} onclick={() => file(item)}>Filing</button>{/if}
            {#if admin && item.submission && (item.submission.can_undo || item.submission.waiting)}
              <DecisionActions id={item.id} name={'Decision #' + item.number} decision={item.submission}
                review={() => reviewing = { proposal: item.id }}/>
            {/if}
            {#if item.status === 'active'}
              <button class="link" onclick={() => edit(item)}>{admin ? 'Supersede' : 'Propose replacement'}</button>
            {:else if admin && !item.submission?.waiting}
              <Button size="sm" onclick={() => edit(ws.data!.decisions.find(d => d.id === item.supersedes), item)}><Check size={14}/> Accept</Button>
            {/if}
          </div>
          <h3>{reference(item, 'Decision')}</h3>
          {#if group.key === several}<p class="dim small">{touched(item.id)}</p>{/if}
          <DecisionFiling filing={item} later={false}/>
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

{#if reviewing && admin}
  {const proposal = $derived(reviewing.proposal)}
  <Deferred label="Review decisions" load={() => import('./DecisionReview.svelte')} close={() => reviewing = undefined}>
    {#snippet children(DecisionReview)}
      <DecisionReview project={ws.project!} {proposal} opened={proposal ? undefined : opened} close={() => reviewing = undefined}/>
    {/snippet}
  </Deferred>
{/if}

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
  <Dialog title={'Filing of Decision #' + filing.number} close={() => filing = undefined}>
    <form class="fields" onsubmit={saveFiling}>
      <h3>{filing.title}</h3>
      <div>
        <Checkbox bind:checked={later}>Later</Checkbox>
        <small class="dim">Agents plan for it and do not build it now.</small>
      </div>
      <Field label="Stream">
        <select data-focus bind:value={stream}>
          <option value="">None</option>
          {#each [...ws.plan.streams].sort((a, b) => a.number - b.number) as s (s.id)}<option value={s.id}>{streamLabel(s)}</option>{/each}
        </select>
      </Field>
      <Field label={'Features · ' + links.length} for="filing-features">
        <div class="choices" id="filing-features" role="group" aria-label="Features">
          {#each choices as f (f.id)}
            <Checkbox value={f.id} bind:group={links}>{reference(f, 'Feature')}</Checkbox>
          {:else}
            <small class="dim">No features yet.</small>
          {/each}
        </div>
      </Field>
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button type="button" onclick={() => filing = undefined}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy}>Save</Button>
      </div>
    </form>
  </Dialog>
{/if}

{#if modal}
  <Dialog title={accepting ? 'Accept decision' : prior ? 'Replace decision' : admin ? 'New decision' : 'Propose decision'} close={() => modal = false}>
    <form class="fields" onsubmit={submit}>
      {#if replaced.length}
        <div>
          {#each replaced as old (old.id)}<h3>Replaces {reference(old, 'Decision')}</h3>{/each}
          {#if prior && prior.body !== prior.title}<p class="original">{prior.body}</p>{/if}
        </div>
      {/if}
      {#if replaced.length}
        <p class="small dim">Publishing updates linked features. Competing proposals may be archived. Proposals that need review stay open.</p>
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
