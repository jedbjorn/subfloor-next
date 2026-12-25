<script lang="ts">
  import { untrack } from 'svelte'
  import FileText from '@lucide/svelte/icons/file-text'
  import ClipboardList from '@lucide/svelte/icons/clipboard-list'
  import Pencil from '@lucide/svelte/icons/pencil'
  import History from '@lucide/svelte/icons/history'
  import Lock from '@lucide/svelte/icons/lock'
  import Copy from '@lucide/svelte/icons/copy'
  import Download from '@lucide/svelte/icons/download'
  import { downloadText } from './download'
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import SquareKanban from '@lucide/svelte/icons/square-kanban'
  import { workspace as ws } from './workspace.svelte'
  import { frozenLabel, type PlanDoc, type SavedDoc } from './planning'
  import { documentLabel, featureLabel, reference } from './references'
  import { featureFor, openFeature } from './planView'
  import { groupByStream, groupLabel, labelled } from './streamGroups'
  import { compact } from './viewport.svelte'
  import { timestamp, message } from './api'
  import MarkdownReader from './MarkdownReader.svelte'
  import DocumentEditor from './DocumentEditor.svelte'
  import Dialog from './Dialog.svelte'
  import OpenConverter from './converter/OpenConverter.svelte'
  import Converter from './converter/Converter.svelte'
  import InstructionText from './InstructionText.svelte'
  import { instructionFile } from './instructions'
  import Eye from '@lucide/svelte/icons/eye'
  import Evidence from './Evidence.svelte'
  import { Button, GroupLabel } from './lib/ui'

  let { docs }: { docs: PlanDoc[] } = $props()
  let kind = $state('all')
  let edit = $state.raw<{ doc: SavedDoc; restore?: SavedDoc }>()
  let panel = $state.raw<{ doc: SavedDoc; launch: boolean }>()
  // A document reads in MD Converter. Quick preview is the secondary view.
  let preview = $state(false)
  let tasks = $state(false)
  let matching = $derived(docs.filter(d => {
    if (kind === 'retired') return d.retired
    if (kind === 'frozen') return d.frozen
    return !d.retired && (kind === 'all' || (d.kind === kind && !d.frozen))
  }))
  // Checklists made from v1 tasks stay out of the way until asked for.
  let lists = $derived(matching.filter(d => d.task_list).length)
  let filtered = $derived(tasks ? matching : matching.filter(d => !d.task_list))
  $effect(() => { if (ws.route.doc && ws.plan.docs.some(d => d.id === ws.route.doc && d.task_list)) tasks = true })
  // A document sits with its feature's stream. Inside a stream a feature's documents stay together,
  // features by number as on the Roadmap, then the documents of no feature. Each feature reads
  // specs first, then docs, both by number: an edit never moves a row.
  let features = $derived(new Map(ws.plan.features.map(f => [f.id, f])))
  let groups = $derived.by(() => {
    const place = (d: PlanDoc) => features.get(d.feature_id ?? '')?.number ?? Number.MAX_SAFE_INTEGER
    const specs = (d: PlanDoc) => d.kind === 'spec' ? 0 : 1
    return groupByStream(
      [...filtered].sort((a, b) => place(a) - place(b) || specs(a) - specs(b) || a.number - b.number),
      ws.plan.streams, d => features.get(d.feature_id ?? '')?.stream_id)
  })
  let named = $derived(labelled(groups, ws.route.stream))
  // With none picked the first one on screen is open, where there is room to read beside the list.
  let chosen = $derived(ws.route.doc ? ws.plan.docs.find(d => d.id === ws.route.doc)
    : compact.current ? undefined : groups[0]?.items[0])
  let key = $derived(chosen && chosen.id + ':' + chosen.revision)
  // A saved or linked document can sit far down its stream: bring its row into view. Only when
  // it is opened or saved, so a project refresh leaves a list that is being scrolled alone.
  let list = $state<HTMLElement>()
  let opened = $derived(ws.route.doc && key)
  $effect(() => { if (opened) list?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' }) })
  let full = $state.raw<SavedDoc>()
  let error = $state('')

  // Project refreshes are frequent. Only re-fetch when selection or revision changes.
  $effect(() => {
    const id = key?.split(':')[0]
    preview = false
    let current = true
    error = ''
    full = undefined
    if (id) {
      untrack(() => ws.getDoc(id)).then(doc => { if (current) full = doc })
        .catch(e => { if (current) error = message(e) })
    }
    return () => { current = false }
  })

  function download(doc: SavedDoc) {
    downloadText(doc.title.replace(/\.md$/i, '') + '.md', doc.body, 'text/markdown')
  }
</script>

<div class={['split-view', { opened: !!ws.route.doc }]}>
  <aside class="sidebar" aria-label="Documents">
    <div class="pane-bar filter">
      <select class="control" aria-label="Document filter" bind:value={kind} onchange={() => ws.navigate({ doc: undefined })}>
        <option value="all">All docs and specs</option>
        <option value="doc">Documents</option>
        <option value="spec">Active specs</option>
        <option value="frozen">Frozen docs and specs</option>
        <option value="retired">Retired</option>
      </select>
    </div>
    {#if lists}
      <p class="lists small dim">
        {lists} task {lists === 1 ? 'list' : 'lists'} {tasks ? 'shown' : 'hidden'} ·
        <button class="link" onclick={() => tasks = !tasks}>{tasks ? 'Hide' : 'Show'}</button>
      </p>
    {/if}
    <div class="list" bind:this={list}>
      {#each groups as group (group.key)}
        <div class="group" role={named ? 'group' : undefined} aria-labelledby={named ? 'group-' + group.key : undefined}>
          {#if named}
            <GroupLabel as="h2" id={'group-' + group.key} count={group.items.length} title={group.stream?.purpose || undefined}>{groupLabel(group)}</GroupLabel>
          {/if}
          {#each group.items as doc (doc.id)}
            <button aria-current={chosen?.id === doc.id ? 'page' : undefined} onclick={() => ws.navigate({ doc: doc.id })}>
              {#if doc.frozen}<Lock size={16}/>{:else if doc.kind === 'spec'}<ClipboardList size={16}/>{:else}<FileText size={16}/>{/if}
              <div class="grow">
                <h3>{reference(doc, doc.kind === 'spec' ? 'Spec' : 'Doc')}</h3>
                <small>{doc.frozen ? 'Frozen · ' : ''}Revision {doc.revision} · {timestamp(doc.updated_at)}</small>
                {#if doc.feature_id}<small>{featureLabel(featureFor(doc.feature_id))}</small>{/if}
              </div>
            </button>
          {/each}
        </div>
      {:else}
        <p class="dim small">{ws.plan.docs.length ? 'No matching documents.' : 'Use New document or Save to Docs in chat.'}</p>
      {/each}
    </div>
  </aside>
  <section>
    {#if full}
      {const feature = $derived(featureFor(full.feature_id))}
      <div class="pane-bar details">
        <button class="icon back" aria-label="Back to documents" onclick={() => ws.navigate({doc: undefined})}><ArrowLeft size={17}/></button>
        <div class="grow">
          <h2>{documentLabel(full)}</h2>
          {#if full.retired}<span class="dim small">Retired</span>{/if}
          {#if full.changed_by}<p class="dim small">{full.changed_by} · {timestamp(full.updated_at)}</p>{/if}
          {#if feature}
            <button class="link" onclick={() => openFeature(feature.id)}><SquareKanban size={13}/>{featureLabel(feature)}</button>
          {:else if full.feature_id}<span class="dim small">Feature unavailable</span>{/if}
        </div>
        <div class="tools row wrap">
          {#if !full.frozen}
            <Button onclick={() => panel = {doc: full!, launch: false}}><History size={14}/> History</Button>
            {#if full.kind === 'spec' && !full.retired}
              <Button onclick={() => panel = {doc: full!, launch: true}}>Review spec</Button>
            {/if}
          {/if}
          {#if instructionFile(full.title)}
            <!-- A boot document or skill reads as plain text. -->
          {:else if preview}
            <OpenConverter onclick={() => preview = false}/>
          {:else}
            <button class="icon" title="Quick preview" aria-label="Quick preview" onclick={() => preview = true}><Eye size={16}/></button>
          {/if}
          <button class="icon" data-blob-download="md" title="Download Markdown" aria-label="Download Markdown" onclick={() => full && download(full)}><Download size={16}/></button>
          {#if !full.frozen}
            <Button onclick={() => edit = {doc: full!}}><Pencil size={14}/> Edit</Button>
          {/if}
        </div>
      </div>
      {#if full.frozen}
        <div class="history row small">
          <Lock size={15} class="accent"/>
          <div class="grow">
            <strong>{frozenLabel(full)}</strong>
            <p class="dim">Read-only · Excluded from future sprints</p>
          </div>
          <Button onclick={() => edit = {doc: full!}}><Copy size={14}/> New draft</Button>
        </div>
      {/if}
      {#if full.kind === 'spec' && full.feature_id}
        {#key full.feature_id}<div class="of-spec"><Evidence project={ws.project!.id} feature={full.feature_id}/></div>{/key}
      {/if}
      {#key key}
        {#if instructionFile(full.title)}
          <div class="read plain"><InstructionText text={full.body}/></div>
        {:else if preview}
          <div class="read"><MarkdownReader text={full.body}/></div>
        {:else}
          <div class="read converted">
            <Converter inline title={full.title} source={{ document_id: full.id, revision: full.revision }}
              close={() => {}} preview={() => preview = true}/>
          </div>
        {/if}
      {/key}
    {:else if ws.route.doc && !chosen || error}
      <div class="empty">
        <h3>{error || 'This document is unavailable.'}</h3>
        <Button onclick={() => ws.navigate({doc: undefined})}>Back to documents</Button>
      </div>
    {:else if chosen}
      <div class="empty">Loading document…</div>
    {:else}
      <div class="empty">
        <FileText size={32} class="accent"/>
        <h2>{ws.plan.docs.length ? 'No matching documents' : 'Your project library'}</h2>
        {#if ws.plan.docs.length}
          <p>Try changing the filters.</p>
        {/if}
      </div>
    {/if}
  </section>
</div>

{#if edit}
  <DocumentEditor {...edit} close={() => edit = undefined} saved={() => { if (kind === 'frozen') kind = 'all' }}/>
{:else if panel}
  {#await import('./DocumentHistory.svelte')}
    <Dialog title="Loading…" close={() => panel = undefined}><p role="status">Opening document tools…</p></Dialog>
  {:then view}
    <view.default {...panel} close={() => panel = undefined}
      restore={revision => { edit = {doc: panel!.doc, restore: revision}; panel = undefined }}/>
  {:catch}
    <Dialog title="Document unavailable" close={() => panel = undefined}>
      <p role="alert">Couldn’t open document tools. Reload the page to try again.</p>
    </Dialog>
  {/await}
{/if}

<style>
  aside, section { display: flex; flex-direction: column; min-height: 0; min-width: 0 }
  .filter { padding-inline: 14px }
  .lists { padding: 8px 14px; border-bottom: 1px solid var(--line) }
  .list, .read { overflow: auto; flex: 1 }
  .converted { display: flex; flex-direction: column; overflow: hidden; min-height: 0 }
  .plain { padding: var(--gutter) }
  .list { padding: 8px; overflow-wrap: anywhere }
  .list p { margin: 15px 8px }
  .group + .group { margin-top: 10px }
  /* In a long list the label of the stream being read stays at the top. */
  .group :global(.group-label) { position: sticky; top: -8px; z-index: 1; padding: 12px 13px 8px; background: var(--bg) }
  .list button {
    width: 100%; margin-bottom: 4px; padding: 11px 12px; text-align: left; align-items: flex-start; gap: 10px;
    color: var(--dim); border: 1px solid transparent; border-radius: 11px; scroll-margin: 36px 0 8px;
  }
  .list button :global(svg) { margin-top: 2px; color: var(--faint) }
  .list button:hover { color: var(--ink) }
  /* The open document: a raised card, as the open conversation is. */
  .list button[aria-current] { background: var(--panel); border-color: var(--line); color: var(--ink); box-shadow: var(--lit), var(--lift-1) }
  .list button[aria-current] :global(svg) { color: var(--blue-text) }
  .list h3 { font-weight: 500; font-size: 13.5px; overflow-wrap: anywhere }
  .list button[aria-current] h3 { font-weight: 560 }
  .list small { font-size: 12px; display: block; color: var(--faint); margin-top: 4px }
  .details { overflow-wrap: anywhere; max-height: 45dvh; overflow-y: auto }
  .details h2 { font-size: 15px }
  section { container-type: inline-size }
  .details .link { max-width: 100%; font-size: 12px; white-space: normal; text-align: left }
  .history { border-bottom: 1px solid var(--line); padding: 12px var(--gutter); background: var(--selection) }
  .history p { margin-top: 3px; line-height: 1.4 }
  .of-spec { max-height: 40dvh; overflow-y: auto }
  .of-spec:not(:empty) :global(details) { border-bottom: 1px solid var(--line); padding: 10px var(--gutter) }
  .back { display: none }
  @media (max-width: 860px) {
    .back { display: flex }
    .details { padding-left: 6px }
    .opened aside, .split-view:not(.opened) section { display: none }
  }
  @container (max-width: 705px) {
    .details { flex-wrap: wrap; padding-bottom: 10px }
    .tools { flex-basis: 100% }
  }
  @media (max-width: 705px) {
    .tools { padding-left: 8px }
  }
  @media (max-width: 460px) {
    .tools { gap: 5px }
    .tools :global(.btn) { padding-inline: 8px; font-size: 12px }
    .tools :global(button[aria-label="Open in MD Converter"] span) { display: none }
  }
  @media (max-width: 354px) {
    .tools :global(.btn:not(.open-converter) svg) { display: none }
  }
</style>
