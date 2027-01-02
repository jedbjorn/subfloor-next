<script lang="ts">
  import { Button, Card, Empty, GroupLabel, Picker, Status } from './lib/ui'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import { onDestroy, tick, untrack } from 'svelte'
  import { SvelteMap, SvelteSet } from 'svelte/reactivity'
  import { api, message, timestamp, type DecisionSummary, type EntryLog, type PreferenceSummary } from './api'
  import { workspace as ws } from './workspace.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { featureLabel, reference, streamLabel } from './references'
  import { groupByStream, labelled, type StreamGroup } from './streamGroups'
  import { rulingText, type Stream } from './planning'
  import { decisionLabel, going, markNames, reasonName, retiredWhy, type EntrySummary } from './entries'
  import EntryOpen from './EntryOpen.svelte'
  import EntryReceipts from './EntryReceipts.svelte'
  import Markdown from './Markdown.svelte'
  import InstructionFiles from './InstructionFiles.svelte'
  import Rules from './Rules.svelte'

  // The person's own decisions and preferences, in force at once and theirs to change. Teammates'
  // decisions are read here by name.
  let busy = $state(false)
  let error = $state('')
  let query = $state('')
  // '': what is in force. 'retired', and 'feature' for the longer records linked to one card.
  let status = $state<string>(untrack(() => ws.route.feature ? 'feature' : ws.route.filter ?? ''))
  let feature = $derived(ws.plan.features.find(f => f.id === ws.route.feature))
  let project = $derived(ws.project!.id)
  type Lists = { decisions: DecisionSummary[]; personal_preferences: PreferenceSummary[] }
  let results = $state.raw<{ status: string; lists: Lists }>()
  let searchError = $state('')
  let log = $state.raw<EntryLog>()
  let terms = $derived(query.trim())
  let lookup = $derived(ws.route.decision &&
    (status === 'retired' || ![...ws.data!.decisions, ...ws.data!.personal_preferences].some(e => e.id === ws.route.decision))
    ? ws.route.decision : undefined)
  let search = $derived.by(() => {
    if (!terms && status !== 'retired' && !lookup) return ''
    const params = new URLSearchParams({ query: terms, retired: String(status === 'retired') })
    if (status === 'feature' && ws.route.feature) params.set('feature', ws.route.feature)
    if (lookup) params.set('entry', lookup)
    return params.toString()
  })
  $effect(() => {
    searchError = ''
    const key = search
    const filter = status
    if (!key) { results = undefined; return }
    ws.here('decisions')
    const controller = new AbortController()
    const timer = setTimeout(() => {
      api<Lists>('/projects/' + project + '/entries?' + key, undefined, controller.signal)
        .then(lists => { if (!controller.signal.aborted) results = { status: filter, lists } })
        .catch(e => { if (!controller.signal.aborted) searchError = message(e) })
    }, terms ? 180 : 0)
    return () => { clearTimeout(timer); controller.abort() }
  })
  $effect(() => {
    if (status) return
    ws.here('decisions')
    const controller = new AbortController()
    api<EntryLog>('/entries/log?counts=true&project=' + project, undefined, controller.signal)
      .then(found => log = found).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
  let found = $derived(search ? (results?.status === status ? results.lists : undefined)
    ?? (terms && !status && !lookup ? ws.data! : undefined) : ws.data!)
  let items = $derived((found?.decisions ?? []).filter(d =>
    status !== 'feature' || d.features.some(f => f.id === ws.route.feature)))
  let preferences = $derived(status === 'feature' ? [] : found?.personal_preferences ?? [])
  const byStream = (list: DecisionSummary[]) => groupByStream(list, ws.plan.streams, item => item.stream?.id)
  // The person's own and their teammates' apart in what is in force. The other views are one list.
  let sections = $derived((status
    ? [{ key: status, title: status === 'retired' ? 'My retired decisions'
      : feature ? reference(feature, 'Feature') : 'Feature decisions', list: items }]
    : [{ key: 'mine', title: 'My decisions', list: items.filter(d => d.mine) },
      { key: 'theirs', title: 'Teammates’ decisions', list: items.filter(d => !d.mine) }]
  ).filter(section => section.list.length).map(section => ({ ...section, groups: byStream(section.list) })))
  let places = $derived([
    { key: 'project', title: 'This project', list: preferences.filter(p => !p.global) },
    { key: 'global', title: 'All my projects', list: preferences.filter(p => p.global) },
  ].filter(place => place.list.length))
  const groupName = (group: StreamGroup<DecisionSummary, Stream>) => group.stream ? streamLabel(group.stream) : 'Whole project'
  let rows = $derived(log ? going(log) : [])

  // Each of the person's own entries in force opens in place, as under a reply.
  const opened = new SvelteSet<string>()
  const toggle = (id: string) => opened.has(id) ? opened.delete(id) : opened.add(id)
  /** Open another entry in its list: one in force, or one that is out of force. */
  function show(id: string, out: boolean) {
    status = out ? 'retired' : ''
    query = ''
    ws.navigate({ decision: id })
  }
  const inForce = (id: string) => ws.data!.decisions.some(d => d.id === id)
    || ws.data!.personal_preferences.some(p => p.id === id)
  /** What stands for an entry that is out of force. */
  function replacement(entry: EntrySummary) {
    if (!entry.replaced_by) return
    const target = [...ws.data!.decisions, ...found?.decisions ?? []].find(d => d.id === entry.replaced_by)
    if (target) return { id: target.id, label: decisionLabel(target) }
    const preference = [...ws.data!.personal_preferences, ...found?.personal_preferences ?? []].find(p => p.id === entry.replaced_by)
    return preference && { id: preference.id, label: 'Preference · ' + preference.title }
  }
  $effect(() => {
    const id = ws.route.decision
    void [status, items.length, preferences.length]
    if (id) (document.getElementById('decision-' + id) ?? document.getElementById('preference-' + id))?.scrollIntoView({ block: 'center' })
  })
  async function again(item: DecisionSummary) {
    if (busy) return
    busy = true
    error = ''
    try {
      await api('/entries/' + item.id + '/again', { revision: item.revision })
      await ws.refresh()
    } catch (e) { error = message(e) } finally { busy = false }
  }

  type EntryBody = { id: string; revision: number; body: string }
  const bodyKey = (entry: Pick<EntrySummary, 'id' | 'revision'>) => entry.id + ':' + entry.revision
  const bodies = new SvelteMap<string, string>()
  let listed = $derived([...items, ...preferences])
  let listedKeys = $derived(new Set(listed.map(bodyKey)))
  $effect(() => {
    const keys = listedKeys
    untrack(() => {
      for (const key of bodies.keys()) if (!keys.has(key)) bodies.delete(key)
    })
  })
  const rowsInList = new Map<Element, EntrySummary>()
  const queued = new Map<string, EntrySummary>()
  const requested = new Set<string>()
  const reading = new AbortController()
  let batch: ReturnType<typeof setTimeout> | undefined
  async function readBodies(entries: EntrySummary[]) {
    const ids = entries.map(entry => entry.id)
    const rows = await api<EntryBody[]>('/projects/' + project + '/entry-bodies?ids=' + ids.join(','), undefined, reading.signal)
    if (reading.signal.aborted) return
    for (const row of rows) if (listedKeys.has(bodyKey(row))) bodies.set(bodyKey(row), row.body)
  }
  function loadBody(entry: EntrySummary) {
    const key = bodyKey(entry)
    if (requested.has(key) || bodies.has(key)) return
    queued.set(key, entry)
    if (batch !== undefined) return
    batch = setTimeout(async () => {
      batch = undefined
      const entries = [...queued]
      queued.clear()
      for (const [key] of entries) requested.add(key)
      try {
        await readBodies(entries.map(([, entry]) => entry))
      } catch (e) {
        if (!reading.signal.aborted) error = message(e)
      } finally {
        for (const [key] of entries) requested.delete(key)
      }
    }, 0)
  }

  const near = new IntersectionObserver(changes => {
    for (const change of changes) {
      const row = rowsInList.get(change.target)
      if (row && change.isIntersecting) loadBody(row)
    }
  }, { rootMargin: '350px 0px' })
  function watchBody(entry: EntrySummary) {
    return (node: HTMLElement) => {
      rowsInList.set(node, entry)
      near.observe(node)
      if (untrack(() => entry.id === ws.route.decision || opened.has(entry.id))) loadBody(entry)
      return () => {
        near.unobserve(node)
        rowsInList.delete(node)
      }
    }
  }
  function previewTitle(title: string) {
    const chars = [...title]
    return chars.length > 96 ? chars.slice(0, 95).join('').trimEnd() + '…' : title
  }

  let printing = $state(false)
  async function printPage() {
    if (printing) return
    printing = true
    error = ''
    try {
      const missing = listed.filter(entry => !bodies.has(bodyKey(entry)))
      for (let start = 0; start < missing.length; start += 100) {
        await readBodies(missing.slice(start, start + 100))
      }
      if (reading.signal.aborted) return
      if (listed.some(entry => !bodies.has(bodyKey(entry)))) throw Error('The list changed. Print again.')
      await tick()
      window.print()
    } catch (e) {
      if (!reading.signal.aborted) error = message(e)
    } finally {
      printing = false
    }
  }
  onDestroy(() => {
    near.disconnect()
    clearTimeout(batch)
    reading.abort()
  })
</script>

{#snippet chip(entry: EntrySummary)}
  {#if entry.status !== 'active'}<Status state="stopped" label={retiredWhy(entry)} size="dense" written/>
  {:else if entry.mark}<Status state="waiting" label={markNames[entry.mark]} size="dense" written/>
  {:else if entry.kind === 'decision'}<Status state="done" label="Active" size="dense" written/>{/if}
{/snippet}

{#snippet when(entry: EntrySummary)}
  {const at = $derived(entry.status === 'active' ? entry.created_at : entry.retired_at ?? entry.created_at)}
  <time title={timestamp(at, true)}>{timestamp(at)}</time>
{/snippet}

{#snippet opener(entry: EntrySummary)}
  <span class="grow"></span>
  {#if entry.status === 'active' && (entry.kind === 'preference' || entry.mine)}
    <button class="link" aria-expanded={opened.has(entry.id)} onclick={() => toggle(entry.id)}>{opened.has(entry.id) ? 'Close' : 'Open'}</button>
  {/if}
{/snippet}

{#snippet after(entry: EntrySummary)}
  {const now = $derived(entry.status !== 'active' ? replacement(entry) : undefined)}
  {#if now}
    <p class="small row wrap"><span class="dim">Now</span>
      <button class="link now" onclick={() => show(now.id, !inForce(now.id))}>{now.label}</button></p>
  {/if}
  {#if opened.has(entry.id) && entry.status === 'active'}<div class="opened"><EntryOpen id={entry.id} retire {show}/></div>{/if}
{/snippet}

<svelte:window onkeydown={e => {
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'p' && !document.querySelector('dialog[open]')) {
    e.preventDefault()
    void printPage()
  }
}}/>

<WorkspacePage title="Decisions" search="Search decisions" bind:query>
  {#snippet actions()}
    <Button disabled={printing} onclick={printPage}>{printing ? 'Preparing…' : 'Print'}</Button>
  {/snippet}
  {#snippet filters()}
    <Picker label="Decision status" bind:value={status}>
      <option value="">Current</option>
      <option value="retired">Retired</option>
      {#if ws.route.feature}<option value="feature">{feature ? reference(feature, 'Feature') : 'Feature decisions'}</option>{/if}
    </Picker>
  {/snippet}
  <Rules/>
  <InstructionFiles/>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if searchError}<p class="alert" role="alert">{searchError}</p>{/if}
  {#each sections as section (section.key)}
    {const named = $derived(labelled(section.groups))}
    <section class="part" aria-labelledby={'part-' + section.key}>
      <GroupLabel as="h2" id={'part-' + section.key} count={section.list.length}>{section.title}</GroupLabel>
      {#each section.groups as group (group.key)}
        <div class="group" role={named ? 'group' : undefined} aria-labelledby={named ? 'group-' + section.key + group.key : undefined}>
          {#if named}
            <GroupLabel as="h3" id={'group-' + section.key + group.key} count={group.items.length} title={group.stream?.purpose || undefined}>{groupName(group)}</GroupLabel>
          {/if}
          {#each group.items as item (item.id)}
            <Card as="article" pad class={{ selected: item.id === ws.route.decision }} id={'decision-' + item.id}>
              <div class="row wrap meta" {@attach watchBody(item)}>
                {@render chip(item)}
                {#if item.distil === 'waits'}<Status state="waiting" label="Long, not distilled yet" size="dense" written/>{/if}
                {#if item.distil === 'rests'}
                  <Status state="warning" label="Left as it is" size="dense" written/>
                  <span>{reasonName(item.distil_why)}</span>
                  {#if item.mine}<Button size="sm" disabled={busy || ws.stale} onclick={() => again(item)}>Try again</Button>{/if}
                {/if}
                {#if !item.mine && item.author}<span class="truncate">{item.author}</span>{/if}
                {@render when(item)}
                {@render opener(item)}
              </div>
              {const body = $derived(bodies.get(bodyKey(item)))}
              <h4>{decisionLabel({ ...item, title: body === undefined ? previewTitle(item.title) : item.title, body })}</h4>
              {#if item.made_on || (item.stream && item.related.length)}
                <p class="dim small where">
                  {#if item.made_on}<span>from {featureLabel(item.made_on)}</span>{/if}
                  {#if item.stream && item.related.length}<span>Also holds for {item.related.map(streamLabel).join(', ')}</span>{/if}
                </p>
              {/if}
              {#if item.features.length}<p class="dim small">{item.features.map(f => reference(f, 'Feature')).join(', ')}</p>{/if}
              {#if item.distilled_into.length}
                <p class="small row wrap"><span class="dim">Distilled into</span>
                  {#each item.distilled_into as line (line.id)}
                    <button class="link" onclick={() => show(line.id, !inForce(line.id))}>Decision #{line.number}</button>
                  {/each}
                </p>
              {/if}
              {const text = $derived(!item.memory && body && rulingText({ title: item.title, body }))}
              {#if text}<Markdown {text}/>{/if}
              {@render after(item)}
            </Card>
          {/each}
        </div>
      {/each}
    </section>
  {/each}
  {#if places.length}
    <section class="part" aria-labelledby="part-preferences">
      <GroupLabel as="h2" id="part-preferences" count={preferences.length}>{status === 'retired' ? 'My retired preferences' : 'My preferences'}</GroupLabel>
      {#each places as place (place.key)}
        <div class="group" role="group" aria-labelledby={'place-' + place.key}>
          <GroupLabel as="h3" id={'place-' + place.key} count={place.list.length}>{place.title}</GroupLabel>
          {#each place.list as item (item.id)}
            <Card as="article" pad class={{ selected: item.id === ws.route.decision }} id={'preference-' + item.id}>
              <div class="row wrap meta" {@attach watchBody(item)}>
                {@render chip(item)}
                {@render when(item)}
                {@render opener(item)}
              </div>
              <p class="preference">{bodies.get(bodyKey(item)) ?? previewTitle(item.title)}</p>
              {@render after(item)}
            </Card>
          {/each}
        </div>
      {/each}
    </section>
  {/if}
  {#if found && !places.length && !sections.length}
    {#if query.trim() || status}
      <Empty role="status">No matching items.</Empty>
    {:else}
      <Empty>
        <BookCheck size={32} class="accent"/>
        <h2>No decisions or preferences yet</h2>
      </Empty>
    {/if}
  {/if}
  {#if !status && !query.trim()}
    <section class="part" aria-labelledby="part-changes">
      <GroupLabel as="h2" id="part-changes" count={ws.data!.entry_receipts.length}>Recent changes</GroupLabel>
      {#if ws.data!.entry_receipts.length}
        <Card pad><EntryReceipts receipts={ws.data!.entry_receipts} listed {show}/></Card>
      {:else}
        <p class="dim small">The engine changed nothing in the last 30 days.</p>
      {/if}
    </section>
    <section class="part" aria-labelledby="part-going">
      <GroupLabel as="h2" id="part-going">How it is going</GroupLabel>
      {#if rows.length}
        <Card pad>
          <dl class="going small">
            {#each rows as row (row.label)}
              <dt>{row.label}</dt>
              <dd><strong>{row.count}</strong>{#if row.detail}<span class="dim">{' · ' + row.detail}</span>{/if}</dd>
            {/each}
          </dl>
        </Card>
      {:else}
        <p class="dim small">Nothing to count in the last 30 days.</p>
      {/if}
    </section>
  {/if}
</WorkspacePage>

<style>
  @media print {
    :global(body:has(main[aria-label="Decisions"])), :global(#app:has(main[aria-label="Decisions"])),
    :global(.shell:has(main[aria-label="Decisions"])), :global(main[aria-label="Decisions"] .page-body) {
      display: block; height: auto; overflow: visible; padding-left: 0;
    }
    :global(.shell:has(main[aria-label="Decisions"]) > :not(main[aria-label="Decisions"])),
    :global(main[aria-label="Decisions"] .search), :global(main[aria-label="Decisions"] .page-meta),
    :global(main[aria-label="Decisions"] .page-actions) { display: none }
    :global(main[aria-label="Decisions"] .page-toolbar) { display: block }
  }
  .part + .part { margin-top: calc(var(--section-gap) + 6px) }
  .part > :global(.group-label) { margin: 10px 0 12px }
  .group + .group { margin-top: var(--section-gap) }
  .group :global(.group-label) { margin: 0 0 10px }
  h4 { font-size: 15px; letter-spacing: -.01em; line-height: 1.35; font-weight: 600 }
  :global(.record.selected) { border-color: var(--accent) }
  .meta { color: var(--dim); font-size: 12px; gap: 12px }
  .where { display: flex; flex-wrap: wrap; gap: 2px 14px }
  .preference { flex-basis: 18rem; font-size: 14px; white-space: pre-wrap; overflow-wrap: anywhere }
  .now { white-space: normal; text-align: left }
  .opened { padding-top: 12px; border-top: 1px solid var(--line) }
  .going { display: grid; grid-template-columns: minmax(0,1fr) minmax(0,1fr); gap: 6px 16px; margin: 0 }
  .going dd { margin: 0 }
  @media (max-width: 600px) { .going { grid-template-columns: minmax(0,1fr) } .going dd { margin-bottom: 6px } }
</style>
