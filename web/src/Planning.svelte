<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import WorkspacePage from './WorkspacePage.svelte'
  import GitBranchPlus from '@lucide/svelte/icons/git-branch-plus'
  import Split from '@lucide/svelte/icons/split'
  import ClipboardList from '@lucide/svelte/icons/clipboard-list'
  import { workspace as ws } from './workspace.svelte'
  import { childStreams, featureFor, flagStream, scopeIds, streamTree } from './planView'
  import { documentLabel, featureLabel, matchesItem, reference, streamLabel } from './references'
  import Documents from './Documents.svelte'
  import DocumentEditor from './DocumentEditor.svelte'
  import Roadmap from './Roadmap.svelte'
  import StreamEditor from './StreamEditor.svelte'
  import AskSplit from './AskSplit.svelte'
  import type { Stream } from './planning'
  import Flags from './Flags.svelte'
  import { Button, Picker } from './lib/ui'
  import { message } from './api'

  let tab = $derived(ws.route.tab)
  let stream = $derived(ws.plan.streams.find(s => s.id === ws.route.stream))
  let children = $derived(stream ? childStreams(stream.id) : [])
  let scope = $derived(scopeIds(ws.route.stream))
  let features = $derived(ws.plan.features.filter(f => !scope || scope.has(f.stream_id)))
  let count = $derived(features.length + (features.length === 1 ? ' feature' : ' features'))
  let editor = $state<'new' | 'split' | 'document'>()
  let asking = $state.raw<Stream>()
  let query = $state('')
  let terms = $derived(query.trim())
  let criteria = $state.raw<{ query: string; ids: Set<string> }>()
  let searchError = $state('')
  $effect(() => {
    const term = terms
    searchError = ''
    if (tab !== 'Roadmap' || !term || /^#\d+$/.test(term)) return
    void ws.data?.plan_marks?.features
    const controller = new AbortController()
    const timer = setTimeout(() => {
      ws.searchCardCriteria(term, controller.signal).then(ids => {
        if (!controller.signal.aborted) criteria = { query: term, ids: new Set(ids) }
      }).catch(e => { if (!controller.signal.aborted) searchError = message(e) })
    }, 180)
    return () => { clearTimeout(timer); controller.abort() }
  })
  let streams = $derived(new Map(ws.plan.streams.map(s => [s.id, s])))
  let selected = $derived(tab === 'Docs' ? 'documents' : tab === 'Flags' ? 'flags' : 'features')
  let labels = $derived(tab === 'Docs' ? 'New document' : tab === 'Flags' ? 'Raise flag' : 'Add feature')

  function linkedFeature(id: string | null) {
    if (id) return featureLabel(featureFor(id))
  }
  function linkedStream(id: string | null) {
    const item = id && streams.get(id)
    if (item) return streamLabel(item)
  }
  function linked(id: string | null) {
    return !scope || scope.has(featureFor(id)?.stream_id ?? null)
  }
  function filter(stream: string) {
    query = ''
    ws.navigate({ stream: stream || undefined, doc: undefined, feature: undefined, flag: undefined })
  }
  function newItem() {
    if (tab === 'Docs') editor = 'document'
    else if (tab === 'Flags') ws.navigate({ flag: 'new' })
    else ws.navigate({ feature: 'new' })
  }
</script>

<!-- Full width for Roadmap’s six columns and Docs’ list beside its reader. Flags has its own standard scrolling body. -->
<WorkspacePage full={tab !== 'Flags'} title={tab} search={'Search ' + selected} bind:query panes detail={tab === 'Docs' && !!ws.route.doc}
  onquery={() => { if (ws.route.doc) ws.navigate({ doc: undefined }) }}>
  {#snippet filters()}
    <Picker label="Filter by stream" value={ws.route.stream ?? ''} onchange={e => filter(e.currentTarget.value)}>
      <option value="">All streams</option>
      <option value="unassigned">Unassigned</option>
      {#each streamTree() as entry}
        <option value={entry.stream.id}>{'↳ '.repeat(entry.level)}{streamLabel(entry.stream)}</option>
      {/each}
    </Picker>
  {/snippet}
  {#snippet actions()}
    {#if tab === 'Docs'}
      <Button onclick={() => ws.navigate({ outputs: '1', doc: undefined })}>My outputs</Button>
    {/if}
    {#if tab === 'Roadmap'}
      <Button class="secondary-icon" title="New stream" aria-label="New stream" onclick={() => editor = 'new'}>
        <GitBranchPlus size={15}/><span class="secondary-label">New stream</span></Button>
    {/if}
    <Button variant="primary" onclick={newItem}><Plus size={16}/> {labels}</Button>
  {/snippet}
  {#if stream}
    <div class={['scope row wrap', { reading: tab === 'Docs' && !!ws.route.doc }]}>
      <div class="grow">
        <!-- Away from the Roadmap the count is the way to the stream's features: all of them, not a sample. -->
        <h3>{streamLabel(stream)} <span class="dim small">·
          {#if tab !== 'Roadmap' && features.length}
            <button class="link" title="Open on Roadmap" onclick={() => ws.navigate({ tab: 'Roadmap' })}>{count}</button>
          {:else}{count}{/if}</span></h3>
        {#if stream.purpose}<p class="small dim">{stream.purpose}</p>{/if}
        {#if stream.changed_by}<p class="small dim">Added by {stream.changed_by}</p>{/if}
        {#if children.length}
          <div class="row wrap descendants">
            <small class="dim">Summary</small>
            {#each children as child}
              <button class="link" onclick={() => filter(child.id)}>{streamLabel(child)}</button>
            {/each}
          </div>
        {/if}
      </div>
      {#if tab === 'Roadmap' && !children.length}
        {#if ws.project!.mode !== 'solo' && features.length >= 2}
          <Button size="sm" aria-label="Ask PLN to suggest a split" onclick={() => asking = stream}>
            <ClipboardList size={14}/><span>Ask PLN<span class="detail">{' to suggest a split'}</span></span>
          </Button>
        {/if}
        <Button size="sm" onclick={() => editor = 'split'}><Split size={14}/> Split stream</Button>
      {/if}
    </div>
  {/if}
  {#if tab === 'Docs'}
    <Documents docs={ws.plan.docs.filter(d => linked(d.feature_id) &&
      (!terms || matchesItem(terms, d, documentLabel(d), linkedFeature(d.feature_id))))}/>
  {:else if tab === 'Flags'}
    <Flags searching={!!terms} items={ws.plan.flags.filter(f => (!scope || scope.has(flagStream(f))) &&
      (!terms || matchesItem(terms, f, reference(f, 'Flag'), f.body, linkedFeature(f.feature_id), linkedStream(flagStream(f)))))}/>
  {:else}
    {#if searchError}<p class="alert" role="alert">{searchError}</p>{/if}
    <Roadmap features={!terms ? features : features.filter(f =>
      criteria?.query === terms && criteria.ids.has(f.id) ||
      matchesItem(terms, f, featureLabel(f), f.summary, linkedStream(f.stream_id)))}/>
  {/if}
</WorkspacePage>

{#if asking}
  <AskSplit stream={asking} close={() => asking = undefined}/>
{:else if editor === 'document'}
  <DocumentEditor close={() => editor = undefined}/>
{:else if editor}
  <StreamEditor parent={editor === 'split' ? stream : undefined} close={() => editor = undefined}/>
{/if}

<style>
  .scope { border-bottom: 1px solid var(--line); padding: 14px var(--gutter); overflow-wrap: anywhere; max-height: 25dvh; overflow-y: auto; flex: none }
  .scope p { margin-top: 3px }
  .scope > .grow { flex-basis: min(100%, 220px) }
  .descendants .link { max-width: 100%; white-space: normal; text-align: left }
  .descendants { margin-top: 7px; gap: 6px 16px }
  @media (max-width: 860px) {
    .scope { padding-block: 9px }
    .reading { display: none }
  }
  @media (max-width: 360px) {
    .detail { display: none }
  }
</style>
