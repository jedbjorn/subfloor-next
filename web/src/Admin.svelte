<script lang="ts">
  import { Button, Card, Picker, SectionLabel, Status } from './lib/ui'
  import { onMount } from 'svelte'
  import GitBranch from '@lucide/svelte/icons/git-branch'
  import AdminNav from './AdminNav.svelte'
  import Diagnostics from './Diagnostics.svelte'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import WorkspacePage from './WorkspacePage.svelte'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import { api, message, timestamp, type Status as RunState } from './api'
  import { workspace as ws } from './workspace.svelte'
  import RunStatus from './RunStatus.svelte'

  type Revision = { branch: string | null; head: string | null; locked: boolean; prunable: boolean }
  type Worktree = {
    id: string; title: string; path: string; git: Revision | null; run: string
    status: RunState; kind: string; created_at: string; settings_match: boolean
  }
  type Declaration = { name: string; file: string; kind: string; version?: string }
  type Overview = {
    checkout: Revision | null; dev: string; check_configured: boolean; git_available: boolean
    worktrees: Worktree[]; more_worktrees: boolean
    inventory: { files: number; skipped: number; limited: boolean; dependencies: Declaration[]; services: Declaration[] }
  }

  let { view }: { view: 'Worktrees' | 'Services' | 'Dependencies' } = $props()
  let project = $derived(ws.project!)
  let data = $state.raw<Overview>()
  let request: AbortController | undefined
  let busy = $state(false)
  let error = $state('')
  let updated = $state('')
  let query = $state('')
  let selected = $state('')
  const batch = 40
  let limit = $state(batch)
  let latest = $derived(data?.worktrees[0])
  let declarations = $derived((view === 'Services' ? data?.inventory.services : data?.inventory.dependencies) ?? [])
  let groups = $derived([...new Set(view === 'Worktrees'
    ? data?.worktrees.map(row => row.status) : declarations.map(row => row.kind))].sort())
  let term = $derived(query.trim().toLowerCase())
  let trees = $derived((data?.worktrees ?? []).filter(row =>
    (!selected || row.status === selected) &&
    [row.title, row.path, row.kind, row.status, row.git?.head, row.git?.branch ?? (row.git ? 'detached' : '')]
      .join(' ').toLowerCase().includes(term)))
  let entries = $derived(declarations.filter(row => (!selected || row.kind === selected) &&
    [row.name, row.kind, row.version, row.file].join(' ').toLowerCase().includes(term)))
  let results = $derived(view === 'Worktrees' ? trees.length : entries.length)

  function clear() {
    query = ''
    selected = ''
    limit = batch
  }
  $effect(() => { view; clear() })
  async function refresh() {
    request?.abort()
    const current = request = new AbortController()
    busy = true
    error = ''
    try {
      const snapshot = await api<Overview>('/projects/' + project.id + '/admin/overview', undefined, current.signal)
      if (current.signal.aborted) return
      data = snapshot
      if (selected && !groups.includes(selected)) selected = ''
      updated = new Date().toLocaleTimeString()
    } catch (e) {
      if (!current.signal.aborted) {
        data = undefined
        error = message(e)
      }
    } finally {
      if (!current.signal.aborted) busy = false
    }
  }
  onMount(() => {
    if (project.role === 'admin') void refresh()
    return () => request?.abort()
  })
</script>

{#snippet revision(git: Revision | null)}
  {#if git}
    <span class="revision row wrap">
      <GitBranch size={14} class="accent"/>
      <span class="truncate">{git.branch ?? 'Detached'}</span>
      {#if git.head}<code title={git.head}>{git.head.slice(0, 9)}</code>{/if}
      {#if git.locked}<small><Status state="locked" label="Locked" size="dense" written/></small>{/if}
      {#if git.prunable}<small><Status state="warning" label="Stale registration" size="dense" written/></small>{/if}
    </span>
  {:else}
    <small><Status state="warning" label={data?.git_available ? 'Not registered' : 'Git unavailable'} size="dense" written/></small>
  {/if}
{/snippet}

<WorkspacePage title="Project admin" search={'Search ' + view.toLowerCase()} bind:query onquery={() => limit = batch}>
  {#snippet filters()}
    <Picker label="Filter by group" bind:value={selected} disabled={!groups.length} onchange={() => limit = batch}>
      <option value="">{view === 'Worktrees' ? 'All statuses' : 'All groups'}</option>
      {#each groups as group}<option value={group}>{group}</option>{/each}
    </Picker>
  {/snippet}
  {#snippet actions()}
    {#if project.role === 'admin'}
      <Button class="secondary-icon" aria-label="Project settings" title="Project settings"
        onclick={() => ws.navigate({ tab: 'Settings' })}>
        <Settings2 size={15}/><span class="secondary-label">Project settings</span>
      </Button>
      <Button disabled={busy} onclick={refresh}><RefreshCw size={14} class={busy ? 'spin' : ''}/> Refresh</Button>
    {/if}
  {/snippet}
  {#snippet tabs()}<AdminNav/>{/snippet}
  <div class="page-note row wrap">
    <span>{project.name} · Read-only{updated && data ? ' · Updated ' + updated : ''}</span>
    {#if view === 'Services' && project.role === 'admin' && ws.data?.can_maintain && !ws.stale}
      <Diagnostics/>
    {/if}
  </div>
  {#if project.role !== 'admin'}
    <p class="alert" role="alert">Project admin access is required.</p>
  {:else if error}
    <p class="alert" role="alert">{error}</p>
  {:else if !data}
    <p class="dim" role="status">Reading project files…</p>
  {:else}
    <Card as="section" class="admin-summary" aria-label="Environment">
      <div>
        <SectionLabel as="h2">Source checkout</SectionLabel>
        {@render revision(data.checkout)}
        <code class="dim location">{project.path}</code>
      </div>
      <div>
        <SectionLabel as="h2">Dev target</SectionLabel>
        <strong>{data.dev}</strong>
        {#if data.dev.toLowerCase() !== 'local'}
          <small><Status state="warning" label="Remote verification" size="dense" written/></small>
        {:else if data.check_configured}
          <small class="dim">Verification command saved</small>
        {:else}
          <small><Status state="warning" label="No verification command saved" size="dense" written/></small>
        {/if}
      </div>
      <div>
        <SectionLabel as="h2">Your latest edit</SectionLabel>
        {#if latest}
          <span class="row wrap"><strong class="kind">{latest.kind}</strong><RunStatus status={latest.status}/></span>
          <small class="dim">
            {#if latest.settings_match}{timestamp(latest.created_at, true)}{:else}<Status state="warning" label="Dev settings have changed" size="dense" written/>{/if}
          </small>
        {:else}
          <span class="dim">No builds or sprints yet</span>
        {/if}
      </div>
    </Card>

    <Card as="section" class="admin-list" aria-label="Project inventory" aria-busy={busy}>
      <div class="scope small dim">
        {#if view === 'Worktrees'}
          Your conversation worktrees and the last build or sprint in each.
          {#if data.more_worktrees}<span class="warn">Showing the latest 100.</span>{/if}
        {:else}
          {view === 'Dependencies' ? 'Direct requirements from source manifests.' : 'Declared services and entry points. Running processes are not checked.'}
          {data.inventory.files} {data.inventory.files === 1 ? 'file' : 'files'} inspected.
          {#if data.inventory.skipped}<span class="warn">{data.inventory.skipped} skipped.</span>{/if}
          {#if data.inventory.limited}<span class="warn">Scan limit reached. Results may be incomplete.</span>{/if}
        {/if}
      </div>

      {#if !results}
        <div class="empty">
          {#if term || selected}
            <p>No matching {view.toLowerCase()}.</p>
            <Button onclick={clear}>Clear filters</Button>
          {:else if view === 'Worktrees'}
            <h3>No conversation worktrees yet</h3>
            <p>Start a build in Chats to work in a separate checkout.</p>
          {:else}
            <p>{view === 'Dependencies' ? 'No supported dependencies found.' : 'No service declarations or entry points found.'}</p>
          {/if}
        </div>
      {:else if view === 'Worktrees'}
        <div class="tree columns" aria-hidden="true"><SectionLabel>Conversation</SectionLabel><SectionLabel>Git revision</SectionLabel><SectionLabel>Latest run</SectionLabel></div>
        {#each trees.slice(0, limit) as tree (tree.id)}
          <article class="tree entry">
            <div class="title">
              <button class="conversation" onclick={() => ws.openThread(tree.id)}>{tree.title}</button>
              <code class="dim location" title={tree.path}>{tree.path}</code>
            </div>
            {@render revision(tree.git)}
            <div class="run">
              <RunStatus status={tree.status}/>
              <small class="dim" title={timestamp(tree.created_at, true)}>
                <span class="kind">{tree.kind}</span> · {timestamp(tree.created_at)}
              </small>
              {#if !tree.settings_match}<small><Status state="warning" label="Previous settings" size="dense" written/></small>{/if}
            </div>
            <button class="link review" onclick={() => ws.openThread(tree.id, tree.run)}>Review run <ArrowUpRight size={14}/></button>
          </article>
        {/each}
      {:else}
        <div class={['declaration', 'columns', { dependency: view === 'Dependencies' }]} aria-hidden="true">
          <SectionLabel>{view === 'Dependencies' ? 'Package' : 'Name'}</SectionLabel>
          {#if view === 'Dependencies'}<SectionLabel>Requested</SectionLabel>{/if}
          <SectionLabel>Group</SectionLabel><SectionLabel>Source</SectionLabel>
        </div>
        {#each entries.slice(0, limit) as row}
          <div class={['declaration', 'entry', { dependency: view === 'Dependencies' }]}>
            <code>{row.name}</code>
            {#if view === 'Dependencies'}<code class="accent">{row.version}</code>{/if}
            <span class="dim">{row.kind}</span><code class="file dim">{row.file}</code>
          </div>
        {/each}
      {/if}
      {#if results > limit}
        <footer><Button onclick={() => limit += batch}>Show more ({results - limit} remaining)</Button></footer>
      {/if}
    </Card>
  {/if}
</WorkspacePage>

<style>
  :global(.admin-summary) { display: grid; grid-template-columns: minmax(0,1.35fr) repeat(2,minmax(0,1fr)); margin-bottom: var(--section-gap); font-size: 13px }
  :global(.admin-summary) > div { min-width: 0; padding: var(--panel-padding); display: flex; flex-direction: column; align-items: flex-start; gap: 5px }
  :global(.admin-summary) > div + div { border-left: 1px solid var(--line) }
  :global(.admin-summary) :global(.eyebrow) { margin-bottom: 5px }
  .location { font-size: 11px; display: block; max-width: 100% }
  .kind { text-transform: capitalize }
  .revision { font-size: 13px; max-width: 100% }
  .revision code { font-size: 11px; padding: 2px 6px; border-radius: 4px; background: var(--hover); color: var(--soft) }
  :global(.admin-list) { overflow: hidden }
  .scope { padding: 16px var(--panel-padding) }
  .tree, .declaration { display: grid; align-items: center; gap: 15px; padding: 15px 20px; border-top: 1px solid var(--line) }
  .tree { grid-template-columns: minmax(0,2fr) minmax(0,1.25fr) minmax(0,.8fr) 93px }
  .title { min-width: 0 }
  .conversation { display: block; font-size: 13px; font-weight: 550; text-align: left; margin-bottom: 5px }
  .conversation:hover { color: var(--accent) }
  .run { display: grid; gap: 3px }
  .declaration { font-size: 12px; padding-block: 11px; grid-template-columns: minmax(0, 1fr) minmax(0, .8fr) minmax(0, 1.4fr) }
  .dependency { grid-template-columns: minmax(0, 1fr) minmax(0, .8fr) minmax(0, .6fr) minmax(0, 1.4fr) }
  .columns { padding-block: 8.5px; background: var(--bg) }
  .entry:hover { background: var(--raised) }
  footer { padding: 14px; text-align: center; border-top: 1px solid var(--line) }
  @media (max-width: 850px) {
    :global(.admin-summary) > div { padding: 14px }
  }
  @media (max-width: 680px) {
    :global(.admin-summary) { grid-template-columns: repeat(2,minmax(0,1fr)); margin-bottom: 14px }
    :global(.admin-summary) > div:first-child { grid-column: 1/-1; border-bottom: 1px solid var(--line) }
    :global(.admin-summary) > div:nth-child(2) { border-left: none }
    .scope, .entry { padding-inline: 13px }
    .columns { display: none }
    .tree, .declaration { grid-template-columns: minmax(0, 1fr) auto; gap: 10px }
    .title, .revision, .file { grid-column: 1 / -1 }
    .declaration { grid-template-columns: repeat(2,minmax(0,1fr)) }
    .dependency .file { grid-column: auto }
    .run { display: flex; gap: 8px; flex-wrap: wrap }
    .review { min-height: 32px }
  }
</style>
