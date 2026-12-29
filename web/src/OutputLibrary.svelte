<script lang="ts">
  import { tick } from 'svelte'
  import Image from '@lucide/svelte/icons/image'
  import Video from '@lucide/svelte/icons/video'
  import FileText from '@lucide/svelte/icons/file-text'
  import Presentation from '@lucide/svelte/icons/presentation'
  import Download from '@lucide/svelte/icons/download'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import WorkspacePage from './WorkspacePage.svelte'
  import OutputRetention from './OutputRetention.svelte'
  import { api, message, timestamp, type Kind, type Output, type WorkRefs } from './api'
  import { workLabel } from './delivery'
  import { featureLabel } from './references'
  import { fileDate, fileSize, types, unavailable } from './output'
  import { serverTime } from './timing'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card } from './lib/ui'

  type Item = Output & WorkRefs & { run_id: string; conversation_id: string; run_kind: Kind; created_at: string }
  type Page = {
    total: number; items: Item[]
    usage: { count: number; bytes: number; kept_count: number; kept_bytes: number
      day_count: number; day_bytes: number; next_expiry: string | null }
  }
  const icons = { image: Image, video: Video, markdown: FileText, deck: Presentation }
  const limit = 40
  const path = '/projects/' + ws.project!.id + '/outputs?'
  // Preserve the list behind a viewer even when a file comes from a different conversation.
  const prior = history.state?.outputFilters
  let kind = $state<string>(prior?.kind ?? '')
  let status = $state<string>(prior?.status ?? '')
  let sort = $state<string>(prior?.sort ?? 'recent')
  let offset = $state<number>(prior?.offset ?? 0)
  let result = $state.raw<Page>()
  let error = $state('')
  let loading = $state(false)
  let refresh = $state(0)
  let viewing = $derived(!!ws.route.output)
  let list: HTMLDivElement
  function page(start: number) {
    offset = start
    if (list) list.scrollTop = 0
  }
  function remember(id: string) {
    history.replaceState({ outputFilters: { kind, status, sort, offset, id } }, '')
  }
  let restore = prior?.id
  $effect(() => {
    refresh
    ws.receivedAt
    if (ws.stale) {
      result = undefined
      return
    }
    if (viewing) return
    const params = new URLSearchParams({ sort, offset: String(offset), limit: String(limit) })
    if (kind) params.set('kind', kind)
    if (status) params.set('status', status)
    const controller = new AbortController()
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])
    loading = true
    error = ''
    api<Page>(path + params, undefined, signal).then(async data => {
      if (controller.signal.aborted) return
      if (offset && offset >= data.total) {
        page(Math.floor(Math.max(0, data.total - 1) / limit) * limit)
        return
      }
      result = data
      if (restore) {
        await tick()
        list?.querySelector<HTMLElement>('[data-output="' + CSS.escape(restore) + '"]')?.focus()
        restore = undefined
      }
    }).catch(e => {
      if (controller.signal.aborted) return
      result = undefined
      error = message(e)
    }).finally(() => { if (!controller.signal.aborted) loading = false })
    return () => controller.abort()
  })
  // Refresh only at the next expiry, including when a filter hides the expiring file.
  $effect(() => {
    const next = result?.usage.next_expiry
    if (!next || viewing) return
    const delay = Date.parse(next) - serverTime(ws.data!.server_ms, ws.receivedAt, performance.now())
    const timer = setTimeout(() => refresh++, Math.max(1000, delay + 250))
    return () => clearTimeout(timer)
  })
</script>

<WorkspacePage title="My outputs" panes>
  {#snippet actions()}
    <Button class="secondary-icon" aria-label="Refresh outputs" disabled={loading} onclick={() => refresh++}>
      <RefreshCw size={14} class={loading ? 'spin' : ''}/><span class="secondary-label">Refresh</span>
    </Button>
    <Button onclick={() => ws.navigate({ outputs: undefined })}>Project docs</Button>
  {/snippet}
  <div class="page-body" bind:this={list}>
    <div class="page-content">
      <p class="page-note">
        Private files in <strong>{ws.project!.name}</strong>. Keep linked files separately.
      </p>
      {#if ws.stale}<p class="warn" role="status">Reconnecting…</p>
      {:else if error}<p class="alert" role="alert">{error}</p>
      {:else if result}
        {const usage = $derived(result.usage)}
        <Card as="section" class="summary" aria-label="Your storage in this project">
          {#each [['All files', usage.count, usage.bytes], ['Kept', usage.kept_count, usage.kept_bytes],
                  ['Next 24 hours', usage.day_count, usage.day_bytes]] as metric}
            <div>
              <h3>{metric[0]}</h3>
              <strong title={metric[2].toLocaleString() + ' bytes'}>{fileSize(Number(metric[2]))}</strong>
              <small>{metric[1]} {metric[1] === 1 ? 'file' : 'files'}</small>
            </div>
          {/each}
          <p>Next expiry · {usage.next_expiry ? fileDate(usage.next_expiry) : 'None scheduled'}</p>
        </Card>
        <div class="filters row wrap">
          <select aria-label="File type" bind:value={kind} onchange={() => page(0)}>
            <option value="">All types</option>
            {#each Object.entries(types) as [key, name]}<option value={key}>{name}</option>{/each}
          </select>
          <select aria-label="Retention" bind:value={status} onchange={() => page(0)}>
            <option value="">All files</option>
            <option value="kept">Kept</option>
            <option value="expiring">Expiring</option>
            <option value="day">Next 24 hours</option>
          </select>
          <select aria-label="Sort outputs" bind:value={sort} onchange={() => page(0)}>
            <option value="recent">Newest first</option>
            <option value="expires">Expiry first</option>
            <option value="size">Largest first</option>
          </select>
          <span class="small dim" role="status">{result.total ? offset + 1 + '–' + (offset + result.items.length) + ' of ' + result.total : '0 files'}</span>
        </div>
        {#each result.items as item (item.id)}
          {const Icon = $derived(icons[item.kind])}
          {const review = $derived(item.run_kind !== 'ask')}
          {const expired = $derived(unavailable(item))}
          <Card as="article" class="output" aria-label={item.name}>
            <div class="row">
              <Icon size={18} class="accent"/>
              <div class="grow">
                <a class="name" href={ws.outputLink(item.id)} data-output={item.id} onclick={() => remember(item.id)}>{item.name}</a>
                <p>{types[item.kind]} · <span title={item.size.toLocaleString() + ' bytes'}>{fileSize(item.size)}</span></p>
              </div>
            </div>
            <div class="source">
              <a href={review ? '?tab=chats&review=' + item.run_id : '?tab=chats&conversation=' + item.conversation_id}
                onclick={e => {
                  if (e.button || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
                  e.preventDefault()
                  remember(item.id)
                  ws.openThread(item.conversation_id, review ? item.run_id : undefined)
                }}>{review ? 'Review ' + workLabel({ kind: item.run_kind, work_ref: item.work_ref }) : 'Open chat'}</a>
              {#if item.feature_ref}<p>{featureLabel(item.feature_ref)}</p>{/if}
              <time datetime={item.created_at} title={timestamp(item.created_at, true)}>{fileDate(item.created_at)}</time>
            </div>
            {#if expired}
              <span class="dim">Expired</span>
            {:else}
              <OutputRetention file={item}/>
              <a class="icon download" href={item.url} download={item.name} title="Download" aria-label={'Download ' + item.name}><Download size={17}/></a>
            {/if}
          </Card>
        {:else}
          <p class="empty">{usage.count ? 'No files match these filters.' : 'No outputs yet.'}</p>
        {/each}
        {#if result.total > limit}
          <div class="actions">
            <Button disabled={!offset} onclick={() => page(offset - limit)}>Previous</Button>
            <Button disabled={offset + limit >= result.total} onclick={() => page(offset + limit)}>Next</Button>
          </div>
        {/if}
      {:else}<p class="dim" role="status">Loading outputs…</p>{/if}
    </div>
  </div>
</WorkspacePage>

<style>
  :global(.surface.summary) { display: grid; grid-template-columns: repeat(3,minmax(0,1fr)); padding: var(--panel-padding); gap: 12px; color: var(--dim); font-size: 12px }
  :global(.surface.summary) h3 { font-size: 12px; font-weight: 500; margin-bottom: 4px }
  :global(.surface.summary) strong { font-size: 20px; color: var(--ink); margin-right: 6px }
  :global(.surface.summary) p { grid-column: 1 / -1; border-top: 1px solid var(--line); padding-top: 9px }
  .filters { margin-block: 16px }
  select { width: auto; min-width: 120px }
  .filters span { margin-left: auto }
  :global(.surface.output) {
    display: grid; align-items: center; gap: 12px;
    grid-template-columns: minmax(0,1fr) minmax(150px, .7fr) minmax(258px,1fr) 32px;
    padding: 12px var(--panel-padding); margin-bottom: 8px; color: var(--dim); font-size: 12px;
  }
  a { text-decoration: none }
  a:hover { text-decoration: underline }
  .name { color: var(--ink); font-size: 14px; font-weight: 550 }
  .source time { display: block }
  @media (max-width: 760px) {
    :global(.surface.output) { grid-template-columns: minmax(0,1fr) auto; gap: 5px 8px }
    .download { grid-column: 2; grid-row: 1 }
    .source, :global(.surface.output > .retention) { grid-column: 1 / -1 }
    .source time { display: inline; margin-left: 6px }
    .source { padding-bottom: 8px; border-bottom: 1px solid var(--line) }
  }
  @media (max-width: 600px) {
    :global(.surface.summary) { gap: 8px; padding: 12px }
    :global(.surface.summary) h3 { font-size: 11px }
    :global(.surface.summary) strong { display: block; font-size: 15px; margin: 0 }
    .filters { margin-block: 12px }
    select { flex: 1 1 40%; padding: 7px 6px; font-size: 12px }
    .filters span { flex-basis: calc(50% - 4px); text-align: right }
  }
</style>
