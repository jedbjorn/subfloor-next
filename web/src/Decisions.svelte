<script lang="ts">
  import { Button, Card, Checkbox, GroupLabel, Status } from './lib/ui'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import Check from '@lucide/svelte/icons/check'
  import { untrack } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, message, timestamp, type Decision, type EntryLog, type Preference } from './api'
  import { workspace as ws } from './workspace.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { featureLabel, matchesItem, reference, streamLabel } from './references'
  import { groupByStream, labelled, type StreamGroup } from './streamGroups'
  import { clicked } from './selection'
  import { rulingText, type Stream } from './planning'
  import { decisionLabel, entriesMark, going, markNames, reasonName, retiredWhy, type Entry } from './entries'
  import Dialog from './Dialog.svelte'
  import EntryOpen from './EntryOpen.svelte'
  import EntryReceipts from './EntryReceipts.svelte'
  import Markdown from './Markdown.svelte'
  import InstructionFiles from './InstructionFiles.svelte'
  import Rules from './Rules.svelte'

  // The person's own decisions and preferences, in force at once and theirs to change. Teammates'
  // decisions are read here by name. Nothing waits for an approval: only a v1 import still proposes.
  let admin = $derived(ws.project!.role === 'admin')
  let busy = $state(false)
  let error = $state('')
  let query = $state('')
  // '': what is in force. 'retired', 'imported', and 'feature' for the longer records linked to one card.
  let status = $state<string>(untrack(() => ws.route.feature ? 'feature' : ws.route.filter ?? ''))
  let feature = $derived(ws.plan.features.find(f => f.id === ws.route.feature))
  let mark = $derived(entriesMark(ws.data))
  // The lists below are read again only for another project or a changed entry, not on every load of the project.
  let project = $derived(ws.project!.id)
  // A proposal only ever comes from an import.
  let imports = $derived(ws.data!.decisions.filter(d => d.imported || d.status === 'proposed'))
  let retired = $state.raw<{ decisions: Decision[]; preferences: Preference[] }>()
  let log = $state.raw<EntryLog>()
  $effect(() => {
    if (status !== 'retired') return
    void mark
    const controller = new AbortController()
    api<NonNullable<typeof retired>>('/projects/' + project + '/entries/retired', undefined, controller.signal)
      .then(found => retired = found).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
  $effect(() => {
    if (status) return
    void mark
    const controller = new AbortController()
    api<EntryLog>('/entries/log?counts=true&project=' + project, undefined, controller.signal)
      .then(found => log = found).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  const matches = (item: Decision) => matchesItem(query, item, reference(item, 'Decision'), item.body, item.author ?? '',
    item.stream ? streamLabel(item.stream) : '', ...item.features.map(f => reference(f, 'Feature')))
  let items = $derived((status === 'imported' ? imports
    : status === 'feature' ? ws.data!.decisions.filter(d => d.features.some(f => f.id === ws.route.feature))
    : status === 'retired' ? retired?.decisions ?? []
    : ws.data!.decisions.filter(d => d.status === 'active')).filter(matches))
  let preferences = $derived((status === 'retired' ? retired?.preferences ?? [] : status ? [] : ws.data!.personal_preferences)
    .filter(item => item.body.toLowerCase().includes(query.trim().toLowerCase())))
  const byStream = (list: Decision[]) => groupByStream(list, ws.plan.streams, item => item.stream?.id)
  // The person's own and their teammates' apart in what is in force. The other views are one list.
  let sections = $derived((status
    ? [{ key: status, title: status === 'retired' ? 'My retired decisions' : status === 'imported' ? 'Imported from v1'
      : feature ? reference(feature, 'Feature') : 'Feature decisions', list: items }]
    : [{ key: 'mine', title: 'My decisions', list: items.filter(d => d.mine) },
      { key: 'theirs', title: 'Teammates’ decisions', list: items.filter(d => !d.mine) }]
  ).filter(section => section.list.length).map(section => ({ ...section, groups: byStream(section.list) })))
  let places = $derived([
    { key: 'project', title: 'This project', list: preferences.filter(p => !p.global) },
    { key: 'global', title: 'All my projects', list: preferences.filter(p => p.global) },
  ].filter(place => place.list.length))
  const groupName = (group: StreamGroup<Decision, Stream>) => group.stream ? streamLabel(group.stream) : 'Whole project'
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
  const inForce = (id: string) => ws.data!.decisions.some(d => d.id === id && d.status === 'active')
    || ws.data!.personal_preferences.some(p => p.id === id)
  /** What stands for an entry that is out of force. */
  function replacement(entry: Entry) {
    if (!entry.replaced_by) return
    const found = [...ws.data!.decisions, ...retired?.decisions ?? []].find(d => d.id === entry.replaced_by)
    if (found) return { id: found.id, label: decisionLabel(found) }
    const preference = [...ws.data!.personal_preferences, ...retired?.preferences ?? []].find(p => p.id === entry.replaced_by)
    return preference && { id: preference.id, label: 'Preference · ' + preference.body }
  }
  // A link to a decision that an import proposed opens the list that holds it.
  $effect(() => {
    const id = ws.route.decision
    if (id && untrack(() => ws.data!.decisions.some(d => d.id === id && d.status === 'proposed'))) status = 'imported'
  })
  $effect(() => {
    const id = ws.route.decision
    void [status, retired, items.length]
    if (id) (document.getElementById('decision-' + id) ?? document.getElementById('preference-' + id))?.scrollIntoView({ block: 'center' })
  })
  async function again(item: Decision) {
    if (busy) return
    busy = true
    error = ''
    try {
      await api('/entries/' + item.id + '/again', { revision: item.revision })
      await ws.refresh()
    } catch (e) { error = message(e) } finally { busy = false }
  }

  // Bulk acceptance is specific to the v1 import. Picks hidden by a search are never sent.
  const picked = new SvelteSet<string>()
  // In the order on screen, so a Shift-click takes the rows between two picks.
  let pickable = $derived(admin && status === 'imported'
    ? sections.flatMap(section => section.groups).flatMap(group => group.items).filter(item => item.status === 'proposed')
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

{#snippet chip(entry: Entry)}
  {#if entry.status === 'proposed'}<Status state="waiting" label="Proposed" size="dense" written/>
  {:else if entry.status !== 'active'}<Status state="stopped" label={retiredWhy(entry)} size="dense" written/>
  {:else if entry.mark}<Status state="waiting" label={markNames[entry.mark]} size="dense" written/>
  {:else if entry.kind === 'decision'}<Status state="done" label="Active" size="dense" written/>{/if}
{/snippet}

{#snippet when(entry: Entry)}
  {const at = $derived(entry.status === 'active' ? entry.created_at : entry.retired_at ?? entry.created_at)}
  <time title={timestamp(at, true)}>{timestamp(at)}</time>
{/snippet}

{#snippet opener(entry: Entry)}
  <span class="grow"></span>
  {#if entry.status === 'active' && (entry.kind === 'preference' || entry.mine)}
    <button class="link" aria-expanded={opened.has(entry.id)} onclick={() => toggle(entry.id)}>{opened.has(entry.id) ? 'Close' : 'Open'}</button>
  {/if}
{/snippet}

{#snippet after(entry: Entry)}
  {const now = $derived(entry.status !== 'active' ? replacement(entry) : undefined)}
  {#if now}
    <p class="small row wrap"><span class="dim">Now</span>
      <button class="link now" onclick={() => show(now.id, !inForce(now.id))}>{now.label}</button></p>
  {/if}
  {#if opened.has(entry.id) && entry.status === 'active'}<div class="opened"><EntryOpen id={entry.id} retire {show}/></div>{/if}
{/snippet}

<WorkspacePage title="Decisions" search="Search decisions" bind:query>
  {#snippet filters()}
    <select aria-label="Decision status" bind:value={status}>
      <option value="">Current</option>
      <option value="retired">Retired</option>
      {#if imports.length || status === 'imported'}<option value="imported">Imported from v1</option>{/if}
      {#if ws.route.feature}<option value="feature">{feature ? reference(feature, 'Feature') : 'Feature decisions'}</option>{/if}
    </select>
  {/snippet}
  <Rules/>
  <InstructionFiles/>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if done}<p class="good" role="status">{done}</p>{/if}
  {#if pickable.length}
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
              <div class="row wrap meta">
                {#if item.status === 'proposed' && pickable.length}
                  <Checkbox aria-label={'Select ' + reference(item, 'Decision')} checked={picked.has(item.id)} onclick={e => pick(item.id, e)}/>
                {/if}
                {@render chip(item)}
                {#if item.distil === 'waits'}<Status state="waiting" label="Long, not distilled yet" size="dense" written/>{/if}
                {#if item.distil === 'rests'}
                  <Status state="warning" label="Left as it is" size="dense" written/>
                  <span>{reasonName(item.distil_why)}</span>
                  {#if item.mine}<Button size="sm" disabled={busy || ws.stale} onclick={() => again(item)}>Try again</Button>{/if}
                {/if}
                {#if item.imported}<span>From v1</span>{/if}
                {#if !item.mine && item.author}<span class="truncate">{item.author}</span>{/if}
                {@render when(item)}
                {@render opener(item)}
              </div>
              <h4>{decisionLabel(item)}</h4>
              {#if item.made_on || (item.stream && item.related.length)}
                <p class="dim small where">
                  {#if item.made_on}<span>from {featureLabel(item.made_on)}</span>{/if}
                  {#if item.stream && item.related.length}<span>Also holds for {item.related.map(streamLabel).join(', ')}</span>{/if}
                </p>
              {/if}
              {#if item.features.length}<p class="dim small">{item.features.map(f => reference(f, 'Feature')).join(', ')}</p>{/if}
              {#if item.status === 'proposed' && item.replaces.length}
                <p class="dim small">Replaces {item.replaces.map(d => reference(d, 'Decision')).join(', ')}</p>
              {/if}
              {#if item.distilled_into.length}
                <p class="small row wrap"><span class="dim">Distilled into</span>
                  {#each item.distilled_into as line (line.id)}
                    <button class="link" onclick={() => show(line.id, !inForce(line.id))}>Decision #{line.number}</button>
                  {/each}
                </p>
              {/if}
              {const text = $derived(!item.memory && rulingText(item))}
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
              <div class="row wrap meta">
                {@render chip(item)}
                {@render when(item)}
                {@render opener(item)}
              </div>
              <p class="preference">{item.body}</p>
              {@render after(item)}
            </Card>
          {/each}
        </div>
      {/each}
    </section>
  {/if}
  {#if !places.length && !sections.length}
    {#if query.trim() || status}
      <p class="empty" role="status">No matching items.</p>
    {:else}
      <div class="empty">
        <BookCheck size={32} class="accent"/>
        <h2>No decisions or preferences yet</h2>
      </div>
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
  .part + .part { margin-top: calc(var(--section-gap) + 6px) }
  .part > :global(.group-label) { margin: 10px 0 12px }
  .group + .group { margin-top: var(--section-gap) }
  .group :global(.group-label) { margin: 0 0 10px }
  h4 { font-size: 15px; letter-spacing: -.01em; line-height: 1.35; font-weight: 600 }
  :global(.record.selected) { border-color: var(--accent) }
  /* The bar of a bulk selection rides above the list as it scrolls: raised, like anything that floats. */
  :global(.surface.bulk) { position: sticky; top: calc(-1 * var(--section-gap)); z-index: 2; margin-bottom: 12px; padding: 8px 14px; gap: 12px; font-size: 13px; background: var(--raised) }
  .meta { color: var(--dim); font-size: 12px; gap: 12px }
  .where { display: flex; flex-wrap: wrap; gap: 2px 14px }
  .preference { flex-basis: 18rem; font-size: 14px; white-space: pre-wrap; overflow-wrap: anywhere }
  .now { white-space: normal; text-align: left }
  .opened { padding-top: 12px; border-top: 1px solid var(--line) }
  .going { display: grid; grid-template-columns: minmax(0,1fr) minmax(0,1fr); gap: 6px 16px; margin: 0 }
  .going dd { margin: 0 }
  @media (max-width: 600px) { .going { grid-template-columns: minmax(0,1fr) } .going dd { margin-bottom: 6px } }
</style>
