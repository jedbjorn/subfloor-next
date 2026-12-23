<script lang="ts">
  import { untrack } from 'svelte'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import { workspace as ws } from './workspace.svelte'
  import { reference } from './references'
  import { matches } from './search'
  import { describeChange, type Entry, type Report } from './legacy'
  import { Button, Card, Checkbox } from './lib/ui'

  let { report }: { report: Report } = $props()
  let counts = $derived(report.counts)
  let current = $derived(counts.decisions - counts.superseded)
  let preview = $derived(report.state === 'preview')
  // A newer export's preview lists only what it would add, update or keep.
  let changes = $derived(preview && !!report.topup)
  let sections = $derived(([
    ['document', 'Documents', counts.documents, counts.drafts + (counts.drafts === 1 ? ' draft' : ' drafts') + ' · ' + counts.frozen + ' frozen · ' + counts.retired + ' retired'],
    ['feature', 'Features', counts.features, counts.blockers + (counts.blockers === 1 ? ' blocker link' : ' blocker links')],
    ['stream', 'Streams', counts.streams, 'Roadmap'],
    ['task', 'Tasks', counts.tasks, counts.unfinished_tasks + ' unfinished'],
    ['flag', 'Flags', counts.flags, counts.open_flags + ' open'],
    ['decision', 'Decisions', counts.decisions, (report.topup ? '' : current + (report.activate ? ' active' : ' proposed') + ' · ') + counts.superseded + ' superseded'],
    ...counts.skills ? [['skill', 'Skills', counts.skills, 'Switched off'] as const] : [],
  ] as const).map(([kind, name, count, detail]) => {
    if (!changes) return [kind, name, count, detail] as const
    const found = report.items.filter(i => i.kind === kind)
    const parts = (['new', 'updated', 'kept'] as const).map(o => [found.filter(i => i.outcome === o).length, o] as const)
    return [kind, name, found.length, parts.filter(p => p[0]).map(p => p.join(' ')).join(' · ') || 'No changes'] as const
  }))
  const names = { stream: 'Stream', feature: 'Feature', document: 'Doc', decision: 'Decision', task: 'Task', flag: 'Flag', skill: 'Skill' }
  let source = $derived(new Map(report.items.map(i => [i.kind + '/' + i.source_id, i])))
  let selected = $state<Entry['kind']>(untrack(() => preview && !changes && current ? 'decision' : sections.find(s => s[2])![0]))
  let query = $state('')
  let status = $state(untrack(() => preview && !changes && current ? (report.activate ? 'active' : 'proposed') : ''))
  let ids = $state(false)
  const batch = 30
  let limit = $state(batch)
  let rows = $derived(report.items.filter(i => i.kind === selected))
  let statuses = $derived([...new Set(rows.flatMap(i => i.retired && i.frozen ? ['retired', 'frozen'] : [i.status])),
    ...rows.some(i => i.changes?.length) ? ['changed'] : [],
    ...(['new', 'updated', 'kept'] as const).filter(o => rows.some(i => i.outcome === o))])
  let number = $derived(/^#\d+$/.test(query.trim()) ? Number(query.trim().slice(1)) : undefined)
  let results = $derived(rows.filter(i =>
    (!status || i.status === status || status === 'frozen' && i.frozen || status === 'changed' && !!i.changes?.length ||
      !!status && i.outcome === status) &&
    (number !== undefined ? i.source_id === number || i.next?.number === number
      : !query.trim() || matches(query, original(i), target(i), i.text, i.id ?? undefined))))
  function select(kind: Entry['kind']) {
    selected = kind
    query = ''
    status = ''
    limit = batch
  }

  function original(item: Entry) {
    const kind = item.doc_kind === 'spec' ? 'Spec' : names[item.kind]
    return reference({ number: item.source_id, title: item.title }, 'v1 ' + kind)
  }

  function target(item: Entry) {
    if (!item.next) return
    const kind = item.kind === 'task' ? 'Checklist' : item.doc_kind === 'spec' ? 'Spec' : names[item.kind]
    const version = item.next.revision ? ' · revision ' + item.next.revision : ''
    return reference(item.next, 'Next ' + kind) + version
  }

  function links(i: Entry) {
    function related(kind: Entry['kind'], number: number) {
      const row = source.get(kind + '/' + number)
      return row ? original(row) : reference({ number }, 'v1 ' + names[kind])
    }
    const feature = i.linked_feature_id ?? i.feature_id
    return [
      i.stream_id && related('stream', i.stream_id),
      feature && related('feature', feature),
      i.document_id && related('document', i.document_id),
      i.seq !== undefined && 'Sequence ' + i.seq,
      i.superseded_by && 'Replaced by ' + related('document', i.superseded_by),
      i.supersedes && 'Replaces ' + related('decision', i.supersedes),
      i.parent_id && 'Parent ' + related('flag', i.parent_id),
      i.blockers?.length && 'Blocked by ' + i.blockers.map(n => related('feature', n)).join(', '),
      i.priority && 'Priority ' + i.priority,
    ].filter(Boolean).join(' · ')
  }

  function importedFeature(item: Entry) {
    if (item.kind !== 'document' && item.kind !== 'task' || !item.feature_id) return
    const row = source.get('feature/' + item.feature_id)
    return row && target(row)
  }

  function open(item: Entry) {
    const id = item.id!
    if (item.kind === 'document' || item.kind === 'task') ws.navigate({ tab: 'Docs', doc: id, stream: undefined })
    else if (item.kind === 'flag') ws.navigate({ tab: 'Flags', flag: id, stream: undefined })
    else if (item.kind === 'decision') ws.navigate({ tab: 'Decisions', decision: id })
    else if (item.kind === 'skill') ws.navigate({ tab: 'Settings', settings: 'skills' })
    else if (item.kind === 'stream') ws.navigate({ tab: 'Roadmap', stream: id })
    else ws.navigate({ tab: 'Roadmap', feature: id, stream: undefined })
  }
</script>

<Card as="section" aria-label="Import records">
  <div class={['categories', sections.length > 6 && 'seven']} role="group" aria-label="Record type">
    {#each sections as [kind, name, count, detail]}
      <button aria-pressed={kind === selected} disabled={!count} onclick={() => select(kind)}>
        <span class="row"><strong>{count}</strong> {name}</span>
        <small>{detail}</small>
      </button>
    {/each}
  </div>
  <div class="filters row wrap">
    <input type="search" class="control" aria-label="Search import records" placeholder="Search name or number…"
      bind:value={query} oninput={() => limit = batch}/>
    <select class="control" aria-label="Record status" bind:value={status} onchange={() => limit = batch}>
      <option value="">All statuses</option>
      {#each statuses as value}<option value={value}>{value.replaceAll('_', ' ')}</option>{/each}
    </select>
    <small class="dim grow">{results.length} of {rows.length}</small>
    {#if !preview}
      <Checkbox bind:checked={ids} class="ids">Show Next IDs</Checkbox>
    {/if}
  </div>
  {#each results.slice(0, limit) as item}
    {const canOpen = $derived(report.state === 'imported' && item.id && (item.kind !== 'decision' || ws.data!.decisions.some(d => d.id === item.id)))}
    {const references = $derived(links(item))}
    {const destination = $derived(target(item))}
    {const feature = $derived(importedFeature(item))}
    <article>
      <div class="title">
        <strong><bdi>{original(item)}</bdi></strong>
        {#if item.text && item.text !== item.title}<p>{item.text}</p>{/if}
        {#if references}<small class="dim">{references}</small>{/if}
        {#if item.changes?.length}<small class="warn">{item.changes.map(describeChange).join(' · ')}</small>{/if}
        {#if canOpen}
          <button class="link" onclick={() => open(item)}>
            <bdi>{destination ?? 'Open in Next · ' + original(item)}</bdi><ArrowUpRight size={14}/>
          </button>
        {:else if destination}
          <span class="small">{destination}</span>
        {/if}
        {#if feature}<small class="dim">{feature}</small>{/if}
        {#if ids}<code class="dim">{item.id}</code>{/if}
      </div>
      <small class="status">{item.outcome ? (item.outcome === 'kept' ? 'kept as in Next' : item.outcome) + ' · ' : ''}{item.retired && item.frozen ? 'frozen · ' : ''}{item.status.replaceAll('_', ' ')}</small>
    </article>
  {:else}
    <p class="empty">No records match these filters.</p>
  {/each}
  {#if results.length > limit}
    <footer><Button onclick={() => limit += batch}>Show more ({results.length - limit} remaining)</Button></footer>
  {/if}
</Card>

<style>
  .categories { display: grid; grid-template-columns: minmax(0,1.35fr) repeat(4,minmax(0,1fr)) minmax(0,1.3fr) }
  .categories button { display: grid; gap: 3px; justify-items: start; text-align: left; padding: 14px; align-content: start; border-bottom: 2px solid transparent }
  .categories button:hover:not(:disabled) { background: var(--raised) }
  .categories button[aria-pressed] { border-radius: 9px 9px 0 0 }
  .categories button[aria-pressed=true] { color: var(--accent); background: var(--selection); border-bottom-color: var(--accent) }
  .categories strong { font-size: 19px }
  .categories small { font-size: 11.5px; color: var(--dim) }
  .filters, article, footer { padding: 12px var(--panel-padding); border-top: 1px solid var(--line) }
  .filters { background: var(--bg) }
  .filters input[type=search] { width: min(100%, 260px) }
  .filters select { width: auto; margin-right: 6px }
  .filters :global(.ids) { font-size: 12px }
  article { display: grid; gap: 12px; grid-template-columns: minmax(0,1fr) auto; align-items: baseline }
  .title { display: grid; gap: 4px; justify-items: start; grid-template-columns: minmax(0,1fr) }
  .title p { white-space: pre-wrap; font-size: 13px }
  .title code { font-size: 11px }
  .title button { text-align: left; white-space: normal; font-size: 13px; max-width: 100% }
  .status { color: var(--soft); text-transform: capitalize }
  footer { text-align: center }
  @media (min-width: 1161px) {
    .seven { grid-template-columns: repeat(7,minmax(0,1fr)) }
  }
  @media (max-width: 1160px) {
    .categories { grid-template-columns: repeat(3,minmax(0,1fr)) }
  }
  @media (max-width: 680px) {
    .categories { grid-template-columns: repeat(2,minmax(0,1fr)) }
    .categories button { padding: 8px 10px; font-size: 13px; gap: 0 }
    .categories strong { font-size: 16px }
    .filters input[type=search] { flex: 1; min-width: 112px }
    .filters select { max-width: 45%; margin: 0 }
    .filters .grow { flex-basis: 50% }
    article { grid-template-columns: minmax(0,1fr); gap: 6px }
  }
</style>
