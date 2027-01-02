<script lang="ts">
  import { Button, Checkbox, Dialog, Field, Picker, Status } from './lib/ui'
  import { untrack } from 'svelte'
  import Pencil from '@lucide/svelte/icons/pencil'
  import Plus from '@lucide/svelte/icons/plus'
  import GitBranch from '@lucide/svelte/icons/git-branch'
  import Flag from '@lucide/svelte/icons/flag'
  import FileText from '@lucide/svelte/icons/file-text'
  import Lock from '@lucide/svelte/icons/lock'
  import { workspace as ws } from './workspace.svelte'
  import { destinations, featureFor, openDoc, openFeature, scopeIds, stages, statuses } from './planView'
  import { activeDocument, awaits, inRelease, type Feature, type FeatureStatus } from './planning'
  import { api, message, timestamp, type DecisionSummary } from './api'
  import CardWaitLink from './CardWaitLink.svelte'
  import DocumentEditor from './DocumentEditor.svelte'
  import Markdown from './Markdown.svelte'
  import FeatureWork from './FeatureWork.svelte'
  import TeamWork from './TeamWork.svelte'
  import { documentLabel, featureLabel, reference, streamLabel } from './references'
  import StreamHints from './StreamHints.svelte'
  import Evidence from './Evidence.svelte'
  import { decisionLabel, markNames, streamLists } from './entries'
  import { merged } from './lastSave'

  let { feature: card, initial, close }: { feature?: Feature; initial: FeatureStatus; close: () => void } = $props()
  let editing = $state(untrack(() => ws.route.feature === 'new'))
  let addingDoc = $state(false)
  let busy = $state(false)
  let error = $state('')
  let detail = $state.raw<Feature & { criteria: string }>()
  let feature = $derived(card && { ...card, criteria: detail?.revision === card.revision ? detail.criteria : undefined })
  $effect(() => {
    if (!card) return
    const { id, revision } = card
    const controller = new AbortController()
    if (untrack(() => detail?.revision) !== revision) {
      ws.getFeature(id, controller.signal).then(result => detail = result)
        .catch(e => { if (!controller.signal.aborted) error = message(e) })
    }
    return () => controller.abort()
  })
  let title = $state('')
  let summary = $state('')
  let criteria = $state('')
  let status = $state(untrack(() => initial))
  let stream = $state(untrack(() => destinations().find(s => s.id === ws.route.stream)?.id ?? ''))
  let picker = $state<HTMLSelectElement>()
  let blockers = $state<string[]>([])
  let decisions = $state<string[]>([])
  let assigned = $derived(ws.plan.streams.find(s => s.id === feature?.stream_id))
  let destination = $derived(ws.plan.streams.find(s => s.id === stream))
  let docs = $derived(ws.plan.docs.filter(d => d.feature_id === feature?.id && activeDocument(d)))
  let history = $derived(ws.plan.docs.filter(d => d.feature_id === feature?.id && d.frozen))
  let unlinked = $derived(ws.plan.docs.filter(d => !d.feature_id && activeDocument(d)))
  let flags = $derived(ws.plan.flags.filter(f => f.feature_id === feature?.id && !f.resolved))
  // What holds for work on this card: the decisions of its stream and those of other streams
  // related to it, the reader's own and by the read rule their teammates'.
  let heldEntries = $state.raw<{ stream: string; decisions: DecisionSummary[] }>()
  let lists = $derived(heldEntries && heldEntries.stream === feature?.stream_id
    ? streamLists(heldEntries.decisions, ws.plan.streams, heldEntries.stream) : undefined)
  $effect(() => {
    const stream = card?.stream_id
    if (!stream) return
    ws.here('decisions')
    const controller = new AbortController()
    api<{ decisions: DecisionSummary[] }>('/projects/' + ws.project!.id + '/entries?stream=' + stream,
      undefined, controller.signal)
      .then(({ decisions }) => { if (!controller.signal.aborted) heldEntries = { stream, decisions } })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
  let linked = $state('')
  let selected = $derived(unlinked.find(d => d.id === linked))

  const fields = ({ title, summary, criteria, status, stream_id, blockers, decisions }: Feature) =>
    ({ title, summary, criteria: criteria ?? '', status, stream_id, blockers, decisions })
  let opened = $state.raw<ReturnType<typeof fields>>()

  function edit() {
    if (!feature || feature.criteria === undefined) return
    opened = fields(feature)
    ;({ title, summary, criteria, status } = opened)
    stream = opened.stream_id ?? ''
    blockers = [...opened.blockers]
    decisions = [...opened.decisions]
    editing = true
  }
  async function submit(e: SubmitEvent) {
    e.preventDefault()
    if (busy) return
    busy = true
    try {
      const form = { title: title.trim(), summary, criteria, status, stream_id: stream || null, blockers, decisions }
      const before = opened
      if (feature && before) await ws.editPlan('features', feature.id, live => merged(before, form, fields(live)))
      else await ws.savePlan('features', form)
      close()
      const scope = scopeIds(ws.route.stream)
      if (scope && !scope.has(stream || null)) ws.navigate({ stream: undefined })
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  // Verified by the person: an ordinary move of the card.
  async function ship() {
    if (!feature || busy) return
    busy = true
    error = ''
    try {
      await ws.moveCard(feature.id, 'shipped')
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  async function attach() {
    if (!linked || !feature || busy) return
    busy = true
    error = ''
    try {
      const doc = await ws.getDoc(linked)
      if (doc.feature_id) throw new Error('This document is already linked. Edit the document to move it.')
      await ws.savePlan('docs', {
        id: doc.id, kind: doc.kind, title: doc.title, body: doc.body,
        feature_id: feature.id, retired: doc.retired,
      })
      linked = ''
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

{#snippet held(name: string, list: DecisionSummary[], related: boolean)}
  <section aria-label={name}>
    <h3>{name} · {list.length}</h3>
    {#each list as decision (decision.id)}
      <div class="row wrap held">
        <button class="link item" onclick={() => ws.navigate({ tab: 'Decisions', decision: decision.id })}>{decisionLabel(decision)}</button>
        {#if related && decision.stream}<span class="dim">from {streamLabel(decision.stream)}</span>{/if}
        {#if !decision.mine && decision.author}<span class="dim">{decision.author}</span>{/if}
        {#if decision.mark}<span class="dim">{markNames[decision.mark]}</span>{/if}
      </div>
    {/each}
  </section>
{/snippet}

<Dialog wide title={editing ? feature ? 'Edit feature' : 'Add feature' : 'Feature'} {close}>
  {#snippet actions()}
    {#if !editing && feature}
      <Button onclick={edit} disabled={feature.criteria === undefined}><Pencil size={14}/> Edit feature</Button>
    {/if}
  {/snippet}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if editing}
    <form class="fields" onsubmit={submit}>
      {#if feature}<h3>{featureLabel(feature)}</h3>{/if}
      <Field label="Feature title"><input data-focus required maxlength="240" bind:value={title} placeholder="What are we building?"/></Field>
      <div class="row fields-row">
        <Field label="Status" class="grow">
          <Picker label="Status" bind:value={status}>
            {#each statuses as value}<option {value}>{stages[value]}</option>{/each}
          </Picker>
        </Field>
        <Field label="Stream" class="grow">
          <Picker wrap label="Stream" bind:element={picker} bind:value={stream} selected={destination ? streamLabel(destination) : 'Unassigned'}>
            <option value="">Unassigned</option>
            {#each destinations() as s}<option value={s.id}>{streamLabel(s)}</option>{/each}
          </Picker>
        </Field>
      </div>
      <StreamHints {stream} {title} {summary} editing={feature?.id} choose={id => { stream = id; picker?.focus() }}/>
      <Field label="Summary"><textarea rows="3" bind:value={summary} placeholder="Scope and motivation"></textarea></Field>
      <Field label="Acceptance criteria"><textarea rows="3" bind:value={criteria} placeholder="What should work when this is done?"></textarea></Field>
      <details>
        <summary>Blockers · {blockers.length}</summary>
        <div class="choices">
          {#each ws.plan.features.filter(f => f.id !== feature?.id) as other}
            <Checkbox line value={other.id} bind:group={blockers}>{featureLabel(other)}</Checkbox>
          {:else}
            <small class="dim">No other features yet.</small>
          {/each}
        </div>
      </details>
      <div class="actions">
        <Button type="button" onclick={() => { error = ''; if (feature) editing = false; else close() }}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={busy || !title.trim()}>{feature ? 'Save changes' : 'Add feature'}</Button>
      </div>
    </form>
  {:else if feature}
    <div class="fields">
      <div>
        <div class="row small dim">
          <span class="accent">{stages[feature.status]}</span><GitBranch size={13}/>
          <span>{assigned ? streamLabel(assigned) : 'Unassigned'}</span>
        </div>
        <h2>{featureLabel(feature)}</h2>
        {#if feature.changed_by && feature.changed_at}
          <p class="small dim">Changed by {feature.changed_by} · {timestamp(feature.changed_at)}</p>
        {/if}
        {#if feature.release}<p class="small dim">{inRelease(feature)}</p>{/if}
        {#if feature.delivered}
          <div class="row wrap delivered">
            {#if feature.delivered.left}
              <p>Delivered in part. Left: {feature.delivered.left}</p>
            {:else}
              <Status state="waiting" label={awaits(feature)} size="dense" written/>
              <CardWaitLink wait={feature.delivered.waits}/>
              <Button size="sm" disabled={busy || ws.stale} onclick={ship}>Ship it</Button>
            {/if}
          </div>
        {/if}
        {#if feature.summary}<Markdown text={feature.summary}/>{/if}
      </div>
      {#key feature.id}<Evidence project={ws.project!.id} feature={feature.id} open/>{/key}
      <TeamWork feature items={ws.data!.team_work.filter(w => w.feature?.id === feature.id)}/>
      {#if feature.criteria}
        <section><h3>Acceptance criteria</h3><Markdown text={feature.criteria}/></section>
      {/if}
      {#if feature.blockers.length}
        <section>
          <h3>Blockers</h3>
          {#each feature.blockers as id}
            {const other = $derived(featureFor(id))}
            {#if other}
              <button class="link item" onclick={() => openFeature(other.id)}>
                <Status state={other.status === 'shipped' ? 'done' : 'waiting'} size="dense" decorative/>
                {featureLabel(other)} · {stages[other.status]}
              </button>
            {/if}
          {/each}
        </section>
      {/if}
      <FeatureWork {feature}/>
      <section>
        <div class="row">
          <h3 class="grow">Docs · {docs.length}</h3>
          <button class="link" onclick={() => addingDoc = true}><Plus size={14}/> New document</button>
        </div>
        {#each docs as doc}
          <button class="link item" onclick={() => openDoc(doc.id)}><FileText size={14}/>{documentLabel(doc)}</button>
        {/each}
        {#if history.length}
          <details class="history">
            <summary>{history.some(doc => doc.kind === 'doc') ? 'Frozen docs and specs' : 'Frozen specs'} · {history.length}</summary>
            {#each history as doc}
              <button class="link item" onclick={() => openDoc(doc.id)}>
                <Lock size={14}/>{documentLabel(doc)} · {timestamp(doc.updated_at)}
              </button>
            {/each}
          </details>
        {/if}
        {#if unlinked.length}
          <div class="row attach">
            <Picker wrap label="Link document" bind:value={linked} selected={selected ? documentLabel(selected) : 'Choose an unlinked document…'}>
              <option value="">Choose an unlinked document…</option>
              {#each unlinked as doc}
                <option value={doc.id}>{documentLabel(doc)}</option>
              {/each}
            </Picker>
            <Button disabled={!selected || busy} onclick={attach}>Link document</Button>
          </div>
        {/if}
      </section>
      <section>
        <div class="row">
          <h3 class="grow">Open flags · {flags.length}</h3>
          <button class="link" onclick={() => ws.navigate({ tab: 'Flags', flag: 'new', feature: feature?.id })}><Plus size={14}/> Raise flag</button>
        </div>
        {#each flags as flag}
          <button class="link item" onclick={() => ws.navigate({ tab: 'Flags', flag: flag.id })}><Flag size={14} class="warn"/>{reference(flag, 'Flag')}</button>
        {/each}
      </section>
      {#if lists}
        {@render held('Stream decisions', lists.own, false)}
        {@render held('Related decisions', lists.related, true)}
      {/if}
      {#if feature.decisions.length}
        <section>
          <button class="link" onclick={() => ws.navigate({ tab: 'Decisions', feature: feature?.id })}>
            View decisions · {feature.decisions.length}
          </button>
        </section>
      {/if}
    </div>
  {:else}
    <p class="dim">This feature is unavailable.</p>
  {/if}
</Dialog>

{#if addingDoc && feature}
  <DocumentEditor feature={feature.id} close={() => addingDoc = false}/>
{/if}

<style>
  .alert { margin-bottom: 12px }
  summary { cursor: pointer; font-size: 13px; font-weight: 500; color: var(--soft) }
  h2 { margin: 9px 0; font-size: 20px }
  section { border-top: 1px solid var(--line); padding-top: 14px; font-size: 13px }
  section > h3 { margin-bottom: 7px }
  .item { display: flex; max-width: 100%; margin-top: 9px; white-space: normal; text-align: left }
  .held { gap: 0 12px; align-items: baseline }
  .attach, .history { margin-top: 12px }
  .fields-row { align-items: flex-start }
  .accent { flex: none }
  .delivered { gap: 10px; margin: 8px 0; font-size: 13px }
  @media (max-width: 550px) {
    .fields-row, .attach { flex-direction: column; align-items: stretch }
  }
</style>
