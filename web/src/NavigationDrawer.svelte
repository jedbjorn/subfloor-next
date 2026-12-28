<script lang="ts">
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import Server from '@lucide/svelte/icons/server'
  import Star from '@lucide/svelte/icons/star'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import Mail from '@lucide/svelte/icons/mail'
  import Plus from '@lucide/svelte/icons/plus'
  import Search from '@lucide/svelte/icons/search'
  import Telescope from '@lucide/svelte/icons/telescope'
  import X from '@lucide/svelte/icons/x'
  import { tick, untrack } from 'svelte'
  import type { Project } from './api'
  import { devopsLabel, levelLabels } from './attention'
  import { attention } from './attention.svelte'
  import Badge from './Badge.svelte'
  import ProjectSignals from './ProjectSignals.svelte'
  import { ordered, starredProjects, storeStarred, used } from './projectOrder'
  import { matches } from './search'
  import { workspace as ws } from './workspace.svelte'
  import Dialog from './Dialog.svelte'
  import { SectionLabel } from './lib/ui'

  let { close: closed, add, invite, preview }: {
    preview: boolean
    close: () => void
    add: () => void
    invite: () => void
  } = $props()
  let drawer = $state<ReturnType<typeof Dialog>>()
  // Leaving goes through the drawer, which slides back first.
  const close = () => void drawer?.leave()

  let inspected = $state<string>()
  let query = $state('')
  let input = $state<HTMLInputElement>()
  let user = $derived(ws.data?.user)
  let starred = $derived(starredProjects(user ?? ''))
  // Worked out on opening and when a star changes, so rows hold still under the pointer.
  let places = $derived.by(() => {
    const who = user ?? '', stars = starred
    return untrack(() => new Map(ordered(who, ws.data?.projects ?? [], stars).map((p, place) => [p.id, place])))
  })
  let projects = $derived((ws.data?.projects ?? []).filter(p =>
    matches(query, p.name, p.path, p.shared ? 'Shared' : 'Personal'))
    .sort((a, b) => (places.get(a.id) ?? places.size) - (places.get(b.id) ?? places.size)))
  let levels = $derived(attention.levels)
  // Activity from a reconnecting workspace may be out of date.
  let statusError = $derived(!!user && (ws.stale || attention.failed))

  function selected(project: Project) {
    return !ws.route.global && !ws.route.ops && !ws.route.research && ws.project?.id === project.id
  }

  function switchTo(project: Project) {
    // The open one too: the person may not have picked it themselves.
    used(user!, project.id)
    close()
    if (!selected(project)) ws.switchProject(project.id)
  }

  async function star(project: string, event: MouseEvent) {
    const button = event.currentTarget as HTMLElement, held = button === document.activeElement
    starred = starred.includes(project) ? starred.filter(id => id !== project) : [...starred, project]
    storeStarred(user!, starred)
    // Moving the row drops the focus. Only the keyboard follows it there.
    await tick()
    if (held) button.focus({ preventScroll: event.detail > 0 })
  }

  function goGlobal() {
    close()
    ws.navigate({ global: '1' })
  }

  function research() {
    close()
    ws.navigate({ research: '1', run: undefined })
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

<Dialog bind:this={drawer} title="Navigation" drawer="left" close={closed} {preview}>
  <div class="navigation">
    <button class="entry" aria-current={ws.route.global ? 'page' : undefined} onclick={goGlobal}
      aria-describedby={levels.settings === 'none' ? undefined : 'global-settings-status'}>
      <Settings2 size={17}/><span class="grow">Global settings</span>
      {#if levels.settings !== 'none'}
        <Badge kind="settings" level={levels.settings} decorative/>
        <span id="global-settings-status" hidden>{levelLabels[levels.settings]}</span>
      {/if}
    </button>
    <button class="entry" aria-current={ws.route.research ? 'page' : undefined} onclick={research}>
      <Telescope size={17}/><span class="grow">Research</span>
    </button>
    <section>
      <div class="row heading">
        <SectionLabel as="h3" class="grow">Projects</SectionLabel>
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
      <div class="list" aria-busy={attention.loading}>
        {#each projects as p (p.id)}
          {const on = $derived(starred.includes(p.id))}
          <div class={['item', { selected: selected(p) }]}>
            <FolderGit2 size={20} class={selected(p) ? 'accent' : 'dim'}/>
            <button class="project" aria-current={selected(p) ? 'true' : undefined} onclick={() => switchTo(p)}
              aria-describedby={'sharing-' + p.id}>
              <span class="project-name">{p.name}</span>
            </button>
            <button class="icon star" aria-pressed={on} aria-label={'Star ' + p.name} title={on ? 'Unstar' : 'Star'}
              onclick={e => star(p.id, e)}><Star size={16} fill={on ? 'currentColor' : 'none'}/></button>
            <span class={['sharing', { shared: p.shared }]} id={'sharing-' + p.id}>{p.shared ? 'Shared' : 'Personal'}</span>
            <div class="signals">
              {#if !statusError}<ProjectSignals project={p.id} bind:inspected/>{/if}
            </div>
          </div>
        {:else}
          <p class="small dim empty-list">{query.trim() ? 'No matching projects.' : 'No projects available.'}</p>
        {/each}
      </div>
      {#if ws.data?.invitations.length}
        <button class="entry invitations" onclick={invite}><Mail size={17}/> Invitations · {ws.data.invitations.length}</button>
      {/if}
    </section>
    <section class="server">
      <SectionLabel as="h3">Server</SectionLabel>
      <a class="entry" href="/servers/index.html" aria-label="Switch server" title="Switch server"
        target="_blank" rel="noopener noreferrer" onclick={close}>
        <Server size={17}/><span class="grow truncate">{location.host}</span><ChevronDown size={14}/>
      </a>
      {#if ws.opsPlace}
        <button class="entry" aria-current={ws.route.ops ? 'page' : undefined} onclick={() => { close(); ws.devOps() }}
          aria-describedby={levels.devops === 'none' ? undefined : 'devops-status'}>
          <MessagesSquare size={17}/><span class="grow truncate">DevOps{ws.opsPlace === 'project' ? ' · ' + ws.project!.name : ''}</span>
          {#if levels.devops !== 'none'}
            <Badge kind="settings" level={levels.devops} decorative/>
            <span id="devops-status" hidden>{devopsLabel(attention.items)}</span>
          {/if}
        </button>
        {#if ws.data?.is_owner && ws.project}
          <button class="entry" onclick={serverMachines}><Server size={17}/> Server machines</button>
        {/if}
      {/if}
    </section>
  </div>
</Dialog>

<style>
  .navigation { display: grid; gap: 20px; min-width: 0 }
  .navigation > .entry + .entry { margin-top: -18px }
  section { min-width: 0 }
  .entry {
    display: flex; align-items: center; justify-content: flex-start;
    gap: 11px; width: 100%; padding: 10px 11px; min-height: 42px;
    border: 1px solid transparent; border-radius: 9px; color: var(--dim); text-decoration: none; font-size: 14px; font-weight: 500;
    text-align: left;
  }
  .entry:hover, .project:hover { color: var(--ink) }
  .entry[aria-current], .item.selected {
    background: var(--raised); border-color: var(--line); color: var(--ink); box-shadow: var(--lit), var(--lift-1);
  }
  .heading { margin-bottom: 10px }
  .add { min-height: 28px }
  .search { position: relative; display: flex; align-items: center; min-width: 0; color: var(--dim); margin-bottom: 10px }
  .search :global(> svg) { position: absolute; left: 10px; pointer-events: none }
  .search input { padding-inline: 34px; color: var(--ink) }
  .search input::-webkit-search-cancel-button { display: none }
  .search button { position: absolute; right: 2px; width: 29px; height: calc(100% - 4px) }
  .list { display: grid; gap: 4px }
  .item {
    position: relative; min-width: 0; display: grid; align-items: center;
    grid-template-columns: 20px 65px minmax(0,1fr) 34px;
    gap: 3px 8px; padding: 8px 6px 8px 11px; color: var(--dim);
    border: 1px solid transparent; border-radius: 9px;
  }
  .item > :global(svg) { grid-row: 1/3 }
  .project {
    grid-column: 2/4; justify-content: flex-start; text-align: left; min-width: 0;
    color: inherit; font-size: 14px; padding: 0;
  }
  /* The whole row switches except the independent star and status controls. */
  .project::before { content: ''; position: absolute; inset: 0; border-radius: 9px }
  .project:focus-visible { outline: none }
  .project:focus-visible::before { outline: 2px solid var(--blue) }
  .sharing {
    grid-column: 2; display: grid; place-items: center; height: 20px; font-size: 11px;
    align-self: start; margin-top: 2px;
    font-weight: 500; border: 1px solid var(--line-2); border-radius: 6px; color: var(--dim);
  }
  .sharing.shared { background: color-mix(in srgb, var(--dim) 14%, transparent) }
  .signals { display: flex; flex-wrap: wrap; gap: 4px; min-height: 24px; min-width: 0 }
  .item:hover .project { color: var(--ink) }
  .star { position: relative; z-index: 1; grid-area: 1/4/3; opacity: 0 }
  .item:hover .star, .item:focus-within .star, .star[aria-pressed=true] { opacity: 1 }
  .item .star[aria-pressed=true] { color: var(--accent) }
  @media (hover: none) { .star { opacity: 1 } }
  @media (pointer: coarse) { .sharing { margin-top: 5px } }
  .project-name { font-weight: 560; line-height: 1.4; overflow-wrap: anywhere }
  .activity-message, .empty-list { padding: 5px 11px }
  .invitations { margin-top: 8px }
  .server { border-top: 1px solid var(--line); padding-top: 14px }
  .server :global(.eyebrow) { margin: 0 11px 6px }
</style>
