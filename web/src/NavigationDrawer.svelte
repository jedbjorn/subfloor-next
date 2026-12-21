<script lang="ts">
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import Server from '@lucide/svelte/icons/server'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import Mail from '@lucide/svelte/icons/mail'
  import Plus from '@lucide/svelte/icons/plus'
  import Search from '@lucide/svelte/icons/search'
  import X from '@lucide/svelte/icons/x'
  import CircleAlert from '@lucide/svelte/icons/circle-alert'
  import CircleCheck from '@lucide/svelte/icons/circle-check'
  import LoaderCircle from '@lucide/svelte/icons/loader-circle'
  import { api, type Project, type ProjectBadge } from './api'
  import { matches } from './search'
  import { workspace as ws } from './workspace.svelte'
  import Dialog from './Dialog.svelte'

  let { close, add, invite }: {
    close: () => void
    add: () => void
    invite: () => void
  } = $props()

  let query = $state('')
  let input = $state<HTMLInputElement>()
  let projects = $derived((ws.data?.projects ?? []).filter(p =>
    matches(query, p.name, p.path, p.shared ? 'Shared' : 'Personal')))
  let badges = $state.raw<Record<string, ProjectBadge>>({})
  let loading = $state(false)
  let statusError = $state(false)
  let user = $derived(ws.data?.user)
  let badgesFor: string | undefined

  $effect(() => {
    // Refresh on drawer open and when new workspace state arrives.
    if (!ws.receivedAt || !user || ws.stale) {
      badges = {}
      badgesFor = undefined
      loading = false
      statusError = !!user && ws.stale
      return
    }
    if (badgesFor !== user) {
      badges = {}
      badgesFor = user
    }
    const controller = new AbortController()
    loading = true
    statusError = false
    void api<Record<string, ProjectBadge>>('/project-badges', undefined, controller.signal).then(result => {
      if (!controller.signal.aborted) badges = result
    }).catch(() => {
      if (!controller.signal.aborted) {
        badges = {}
        statusError = true
      }
    }).finally(() => {
      if (!controller.signal.aborted) loading = false
    })
    return () => controller.abort()
  })

  function selected(project: Project) {
    return !ws.route.global && !ws.route.ops && ws.project?.id === project.id
  }

  function switchTo(project: Project) {
    close()
    if (!selected(project)) ws.switchProject(project.id)
  }

  function goGlobal() {
    close()
    ws.navigate({ global: '1' })
  }

  function serverMachines() {
    close()
    ws.navigate({ tab: 'Admin', admin: 'Server' })
  }

  function clearSearch() {
    query = ''
    input?.focus()
  }
</script>

<Dialog title="Navigation" drawer="left" {close}>
  <div class="navigation">
    <button class="entry" aria-current={ws.route.global ? 'page' : undefined} onclick={goGlobal}>
      <Settings2 size={17}/> Global settings
    </button>
    <section>
      <div class="row heading">
        <h3 class="eyebrow grow">Projects</h3>
        {#if ws.data?.is_owner}
          <button class="link add" onclick={add}><Plus size={16}/> Add project</button>
        {/if}
      </div>
      <div class="search">
        <Search size={16}/>
        <input bind:this={input} class="control" data-focus type="search" aria-label="Search projects" placeholder="Search projects…"
          autocomplete="off" bind:value={query}/>
        {#if query}
          <button class="icon" aria-label="Clear search" onclick={clearSearch}><X size={14}/></button>
        {/if}
      </div>
      {#if statusError}
        <p class="small dim activity-message" role="status">Project activity unavailable</p>
      {/if}
      <div class="list" aria-busy={loading}>
        {#each projects as p (p.id)}
          <button class="project" aria-current={selected(p) ? 'true' : undefined} onclick={() => switchTo(p)}>
            <FolderGit2 size={20} class={selected(p) ? 'accent' : 'dim'}/>
            <span class="grow project-text">
              <span class="project-name">{p.name}</span>
              <small class="truncate dim" title={p.path}>{p.shared ? 'Shared' : 'Personal'} · {p.path}</small>
            </span>
            {#if badges[p.id] === 'attention'}
              <span class="project-status warn" role="img" aria-label="Needs attention" title="Needs attention"><CircleAlert size={18}/></span>
            {:else if badges[p.id] === 'running'}
              <span class="project-status accent" role="img" aria-label="Running" title="Running"><LoaderCircle size={18} class="spin"/></span>
            {:else if badges[p.id] === 'finished'}
              <span class="project-status good" role="img" aria-label="Finished" title="Finished"><CircleCheck size={18}/></span>
            {/if}
          </button>
        {:else}
          <p class="small dim empty-list">{query.trim() ? 'No matching projects.' : 'No projects available.'}</p>
        {/each}
      </div>
      {#if ws.data?.invitations.length}
        <button class="entry invitations" onclick={invite}><Mail size={17}/> Invitations · {ws.data.invitations.length}</button>
      {/if}
    </section>
    <section class="server">
      <h3 class="eyebrow">Server</h3>
      <a class="entry" href="/servers/index.html" aria-label="Switch server" title="Switch server"
        target="_blank" rel="noopener noreferrer" onclick={close}>
        <Server size={17}/><span class="grow truncate">{location.host}</span><ChevronDown size={14}/>
      </a>
      {#if ws.data?.is_owner}
        <button class="entry" aria-current={ws.route.ops ? 'page' : undefined} onclick={() => { close(); ws.devOps() }}>
          <MessagesSquare size={17}/> DevOps
        </button>
        {#if ws.project}
          <button class="entry" onclick={serverMachines}><Server size={17}/> Server machines</button>
        {/if}
      {/if}
    </section>
  </div>
</Dialog>

<style>
  .navigation { display: grid; gap: 20px; min-width: 0 }
  section { min-width: 0 }
  .entry, .project {
    display: flex; align-items: center; justify-content: flex-start;
    gap: 11px; width: 100%; padding: 10px 11px; min-height: 42px;
    border-radius: 8px; color: var(--soft); text-decoration: none; font-size: 13px;
    text-align: left;
  }
  .entry:hover, .project:hover { background: var(--hover); color: var(--ink) }
  .entry[aria-current], .project[aria-current] { background: var(--selection); color: var(--accent) }
  .heading { margin-bottom: 10px }
  .add { min-height: 28px }
  .search { position: relative; display: flex; align-items: center; min-width: 0; color: var(--dim); margin-bottom: 10px }
  .search :global(> svg) { position: absolute; left: 10px; pointer-events: none }
  .search input { padding-inline: 34px; color: var(--ink) }
  .search input::-webkit-search-cancel-button { display: none }
  .search button { position: absolute; right: 2px; width: 29px; height: calc(100% - 4px) }
  .list { display: grid; gap: 4px }
  .project { padding-block: 11px; min-height: 56px }
  .project-text { display: grid; gap: 3px }
  .project-name { font-weight: 560; line-height: 1.4; overflow-wrap: anywhere }
  .project small { display: block; font-size: 11px }
  .project-status { display: grid; place-items: center; flex: none; width: 22px; height: 22px }
  .project-status.warn :global(svg) { color: #694300; fill: #ffda55; stroke-width: 2.2 }
  .project-status.warn :global(circle) { stroke: #b88208; stroke-width: 1.4 }
  .activity-message, .empty-list { padding: 5px 11px }
  .invitations { margin-top: 8px }
  .server { border-top: 1px solid var(--line); padding-top: 14px }
  .server h3 { margin: 0 11px 6px }
</style>
