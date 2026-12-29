<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import Columns3 from '@lucide/svelte/icons/columns-3'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import Ellipsis from '@lucide/svelte/icons/ellipsis'
  import Unplug from '@lucide/svelte/icons/unplug'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import { active, type CheckItem } from './api'
  import { sprintStatus } from './jobs'
  import { workspace as ws, tabs, type Tab } from './workspace.svelte'
  import { ops } from './ops.svelte'
  import { opsQuestions, projectQuestions } from './questions.svelte'
  import { compact } from './viewport.svelte'
  import ProjectForm from './ProjectForm.svelte'
  import Invitations from './Invitations.svelte'
  import Server from '@lucide/svelte/icons/server'
  import Dialog from './Dialog.svelte'
  import Deferred from './Deferred.svelte'
  import Stack from './Stack.svelte'
  import { Button, Card, HeaderCount, Lockup, NavItem, Working } from './lib/ui'
  import Chats from './Chats.svelte'
  import LaunchForm from './LaunchForm.svelte'
  import { devSetup } from './devSetup.svelte'
  import Decisions from './Decisions.svelte'
  import NavigationDrawer from './NavigationDrawer.svelte'
  import Badge from './Badge.svelte'
  import UpdateResult from './UpdateResult.svelte'
  import { levelLabels } from './attention'
  import { attention } from './attention.svelte'

  import Library from '@lucide/svelte/icons/library'
  import Flag from '@lucide/svelte/icons/flag'
  import Map from '@lucide/svelte/icons/map'
  import Terminal from '@lucide/svelte/icons/square-terminal'
  import Usage from './Usage.svelte'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'

  const icons = { Chats: MessagesSquare, Sprints: Columns3, Decisions: BookCheck, Settings: Settings2,
    Docs: Library, Roadmap: Map, Flags: Flag, Admin: Terminal }
  let visibleTabs = $derived(tabs.filter(t => t !== 'Admin' || ws.project?.role === 'admin'))
  let devOps = $derived(!!ws.opsPlace && !!ws.route.ops)
  let showWorkspace = $derived(!!ws.project && !devOps && !ws.route.global && !ws.route.research)
  let railed = $derived(showWorkspace && !ws.loading && !ws.error)
  const primary: Tab[] = ['Chats', 'Sprints', 'Docs']
  let tabsWidth = $state(0)
  let more = $state(false)
  let moreMenu = $state<HTMLDivElement>()
  function navigate(tab: Tab) {
    more = false
    if (compact.current && tab === 'Chats') ws.showInbox()
    else ws.navigate({ tab })
  }
  function dismiss(event: Event) {
    if (!moreMenu?.contains(event.target as Node)) more = false
  }
  $effect(() => {
    const theme = ws.data?.preferences.theme ?? 'Dark'
    const light = matchMedia('(prefers-color-scheme: light)')
    function apply() {
      document.documentElement.dataset.theme = theme === 'System' ? (light.matches ? 'Light' : 'Dark') : theme
    }
    apply()
    light.addEventListener('change', apply)
    return () => light.removeEventListener('change', apply)
  })
  // The person's questions follow the server's mark, on every screen: the
  // chat, the Flags page and Check in read the same ones.
  $effect(() => {
    const data = ws.data
    if (!data || ws.stale) return
    const mark = (data.questions_mark ?? '') + '/' + (ws.project?.plan_revision ?? '')
    const project = data.project_id ?? undefined
    untrack(() => {
      if (project) projectQuestions.sync(data.user, project, mark)
      if (data.is_owner) opsQuestions.sync(data.user, undefined, data.questions_mark ?? '')
    })
  })
  let navigation = $state(false)
  let preview = $state(false)
  let hover: ReturnType<typeof setTimeout> | undefined

  function peek(event: PointerEvent) {
    if (event.pointerType !== 'mouse' || event.buttons) return
    clearTimeout(hover)
    hover = setTimeout(() => {
      if (!showWorkspace || navigation || document.hidden || document.querySelector('dialog[open]')) return
      preview = true
      navigation = true
    }, 140)
  }
  function openNavigation() {
    clearTimeout(hover)
    preview = false
    navigation = true
  }
  // The drawer's dot and badges follow workspace state; the open drawer reads at once.
  // Merely crossing the rail reuses the already authorized snapshot.
  $effect(() => {
    if (ws.receivedAt && ws.data && !ws.stale) attention.refresh(untrack(() => navigation && !preview))
  })
  $effect(() => {
    if (navigation && !preview) untrack(() => attention.refresh(true))
  })
  let drawerLevel = $derived(attention.levels.drawer)
  let projectSettings = $derived((ws.project && attention.levels.projectSettings[ws.project.id]) || 'none')
  let adding = $state(false)
  let connections = $state(false)
  let invitations = $state(false)
  let checking = $state(false)
  let canCheck = $derived(!!ws.data && (ws.data.is_owner || ws.data.projects.length > 0))
  let questions = $derived(ws.stale ? 0 : ws.data?.questions ?? 0)
  // The header count: what has stopped, then what waits on you. Warnings are not counted.
  let stopped = $derived(ws.stale ? 0 : attention.items.filter(item => item.level === 'red').length)
  let chatView = $state(0)
  function trayCheckIn() {
    // Restoring a hidden window can put the workspace into reconnecting
    // state. CheckIn waits for fresh data before displaying any rows.
    if (canCheck && !ws.loading && !ws.error && !document.querySelector('dialog[open]')) checking = true
  }
  function visit(item: CheckItem, review = false) {
    checking = false
    if (item.role === 'OPS') {
      ops.visit(item.conversation_id, item.project_id)
      return
    }
    // Even the selected chat may be scrolled into old turns or filtered out.
    // Drafts stay with their chat in the workspace.
    chatView++
    ws.openThread(item.conversation_id, review ? item.id : undefined, item.project_id)
  }
  let liveCount = $derived(ws.data ? [...ws.data.sprints, ...ws.data.mini_sprints]
    .filter(s => active(sprintStatus(s))).length : 0)
  const planningTabs = ['Roadmap', 'Docs', 'Flags']
  const loadPlanning = () => import('./Planning.svelte')
  onMount(() => {
    const stop = ws.start(() => attention.invalidate())
    const stopAttention = attention.start()
    // On a direct link, load the selected page alongside the workspace data.
    // Deferred handles failures and retries once the workspace is ready.
    if (planningTabs.includes(ws.route.tab) && !ws.route.outputs) void loadPlanning().catch(() => {})
    window.addEventListener('subfloor:check-in', trayCheckIn)
    return () => {
      clearTimeout(hover)
      window.removeEventListener('subfloor:check-in', trayCheckIn)
      stopAttention()
      stop()
    }
  })
</script>

<svelte:head>
  <title>{devOps ? 'DevOps · ' : ws.route.global ? 'Global settings · ' : ws.route.research ? 'Research · ' : ws.project ? ws.route.tab + ' · ' + ws.project.name + ' · ' : ''}Subfloor Next</title>
</svelte:head>
<svelte:window
  onclick={e => {
    if (e.button || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
    const link = (e.target as Element).closest<HTMLAnchorElement>("a[data-output]")
    if (link) {
      e.preventDefault()
      ws.navigate({ output: link.dataset.output, ...(ws.route.outputs && { draft: undefined, conversation: undefined }) })
    }
  }}
  onpointerdown={dismiss}
  onfocusin={dismiss}
  onkeydown={e => { if (e.key === 'Escape') more = false }}/>

<div class={['shell', { railed }]} style:--search-width={showWorkspace && tabsWidth ? tabsWidth * .618 + 'px' : undefined}>
  <header class={{workspace: showWorkspace}}>
    <button class="brand sf-hoverable" id="workspace-home" aria-haspopup="dialog" aria-expanded={navigation}
      aria-label={showWorkspace ? 'Switch project, current project ' + ws.project!.name : 'Open navigation'}
      aria-describedby={ws.data?.invitations.length ? 'navigation-status navigation-invitations' : 'navigation-status'}
      title={(showWorkspace ? 'Open navigation · ' + ws.project!.name : 'Open navigation') + ' · ' + levelLabels[drawerLevel]}
      onclick={openNavigation}>
      <Lockup size={compact.current ? 23 : 26} idle><Badge level={drawerLevel} decorative/></Lockup>
      <span id="navigation-status" hidden>{levelLabels[drawerLevel]}</span>
      {#if showWorkspace}
        <span class="slash" aria-hidden="true">/</span><span class="current-name truncate">{ws.project!.name}</span>
      {/if}
      {#if ws.data?.invitations.length}
        <span class="count" aria-hidden="true">{ws.data.invitations.length}</span>
        <span id="navigation-invitations" hidden>{ws.data.invitations.length} pending invitations</span>
      {/if}
    </button>
    {#if showWorkspace && ws.data}
      <nav class={{ condensed: compact.current }} aria-label="Workspace" bind:clientWidth={tabsWidth}>
        {#each compact.current ? primary : visibleTabs as tab}
          {const Icon = $derived(icons[tab])}
          <NavItem current={ws.route.tab === tab} onclick={() => navigate(tab)}
            aria-describedby={tab === 'Settings' && projectSettings !== 'none' ? 'project-settings-status' : undefined}>
            {#if compact.current}<Icon size={15}/>{/if}{tab}
            {#if tab === 'Settings' && projectSettings !== 'none'}<Badge kind="settings" size="inline" level={projectSettings} decorative/>{/if}
            {#if tab === 'Sprints' && liveCount}
              <span class="count" aria-hidden="true">{liveCount}</span>
            {/if}
          </NavItem>
        {/each}
        {#if compact.current}
          <div class="more" bind:this={moreMenu}>
            <NavItem class={{ active: !primary.includes(ws.route.tab) }} aria-label="More pages" aria-expanded={more}
              onclick={() => more = !more}><Ellipsis size={15}/>{primary.includes(ws.route.tab) ? 'More' : ws.route.tab}
              {#if projectSettings !== 'none' && !primary.includes('Settings') && ws.route.tab !== 'Settings'}<Badge kind="settings" size="inline" level={projectSettings} decorative/>{/if}</NavItem>
            {#if more}
              <div class="menu">
                {#each visibleTabs.filter(t => !primary.includes(t)) as tab}
                  {const Icon = $derived(icons[tab])}
                  <button aria-current={ws.route.tab === tab ? 'page' : undefined} onclick={() => navigate(tab)}
                    aria-describedby={tab === 'Settings' && projectSettings !== 'none' ? 'project-settings-status' : undefined}>
                    <Icon size={16}/>{tab}
                    {#if tab === 'Settings' && projectSettings !== 'none'}<Badge kind="settings" size="inline" level={projectSettings} decorative/>{/if}
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </nav>
      {#if projectSettings !== 'none'}<span id="project-settings-status" hidden>{levelLabels[projectSettings]}</span>{/if}
    {/if}
    <div class="tools row">
      {#if canCheck}
        <HeaderCount blocked={stopped} you={questions} blockedLabel={stopped + (stopped === 1 ? ' needs attention now' : ' need attention now')}
          youLabel={questions + (questions === 1 ? ' question for you' : ' questions for you')}
          onselect={kind => { if (kind === 'you' || attention.levels.exposure !== 'none' || attention.levels.evidence !== 'none') checking = true; else openNavigation() }}/>
        <Button size="sm" class={['check-in', {waiting: questions > 0}]} aria-label="Check in" aria-haspopup="dialog"
          aria-expanded={checking} aria-describedby={questions ? 'question-count' : undefined}
          title="Check in on this server" onclick={() => checking = true}>
          <MessageCircleQuestionMark size={15}/> Check in
        </Button>
        <span hidden id="question-count">{questions} {questions === 1 ? 'question' : 'questions'}</span>
      {/if}
      {#if ws.data}<Usage showUsage={showWorkspace}/>{/if}
    </div>
  </header>
  {#if railed}
    <button class="project-rail" aria-label="Switch projects" aria-haspopup="dialog" aria-expanded={navigation}
      onpointerenter={peek} onpointerleave={() => clearTimeout(hover)} onclick={openNavigation}></button>
  {/if}
  <UpdateResult/>

  {#if ws.error && !ws.loading}
    <main class="center">
      <div class="empty">
        <Unplug size={32} class="warn"/>
        <h2>Couldn’t load your workspace</h2>
        <p role="alert">{ws.error}</p>
        <Button onclick={() => ws.refresh()}>Try again</Button>
        {#if ws.route.project || ws.route.conversation || ws.route.review || ws.route.output}
          <Button onclick={() => ws.switchProject()}>All projects</Button>
        {/if}
      </div>
    </main>
  {:else if ws.loading || !ws.data}
    <main class="center"><span class="loading dim" role="status"><Working variant="line"/> Loading workspace…</span></main>
  {:else if ws.route.research && !devOps}
    <Deferred label="Research" load={() => import('./ResearchPage.svelte')}>
      {#snippet children(ResearchPage)}<ResearchPage/>{/snippet}
    </Deferred>
  {:else if ws.route.global && !devOps}
    <Deferred label="Global settings" load={() => import('./Settings.svelte')}>
      {#snippet children(Settings)}<Settings global/>{/snippet}
    </Deferred>
  {:else if !ws.project}
    <main class="welcome" hidden={devOps}>
      {#if ws.data.is_owner}
        <div class="page-content setup">
          <div class="intro">
            <div class="art"><Stack/></div>
            <h1 class="t-h2">Welcome to Subfloor</h1>
            <p>New here? The DevOps chat can walk you through setup.</p>
            <div class="accounts row wrap">
              <Button variant="primary" onclick={() => ws.devOps()}><MessagesSquare size={15}/> Ask DevOps</Button>
              <Button onclick={() => connections = true}><Server size={15}/> Check connections</Button>
            </div>
          </div>
          <Card class="first-project">
            <h2>Add your first project</h2>
            <ProjectForm/>
          </Card>
        </div>
      {:else if ws.data.invitations.length}
        <div class="page-content pending">
          <h1>Project invitations</h1>
          <p class="dim">Signed in as {ws.data.user}</p>
          <Invitations/>
        </div>
      {:else}
        <div class="page-content">
          <div class="empty">
            <Stack/>
            <h2>No projects available</h2>
            <p>Ask a project admin to invite <strong>{ws.data.user}</strong>.</p>
          </div>
        </div>
      {/if}
    </main>
  {:else if !devOps}
    {#key ws.data.delivery_defaults?.grant ?? ws.project.id}
      {#if devSetup.paused?.launch}
        {const paused = $derived(devSetup.paused.launch)}
        <LaunchForm resume={paused} conversation={paused.conversation} featureId={paused.featureId}
          submitted={paused.submitted} fromPlan={paused.fromPlan} close={() => devSetup.origin = undefined}/>
      {/if}
      {#if ws.route.tab === 'Chats'}
        {#key chatView}<Chats/>{/key}
      {:else if ws.route.tab === 'Sprints'}
        <Deferred label="Sprints" load={() => import('./Sprints.svelte')}>
          {#snippet children(Sprints)}<Sprints/>{/snippet}
        </Deferred>
      {:else if ws.route.tab === 'Docs' && ws.route.outputs}
        <Deferred label="outputs" load={() => import('./OutputLibrary.svelte')}>
          {#snippet children(OutputLibrary)}{#key ws.route.output}<OutputLibrary/>{/key}{/snippet}
        </Deferred>
      {:else if planningTabs.includes(ws.route.tab)}
        {#key ws.route.tab}
          <Deferred label={ws.route.tab} load={loadPlanning}>
            {#snippet children(Planning)}<Planning/>{/snippet}
          </Deferred>
        {/key}
      {:else if ws.route.tab === 'Admin' && ws.project.role === 'admin'}
        {#if ws.route.admin === 'Maintenance'}
          <Deferred label="maintenance" load={() => import('./Maintenance.svelte')}>
            {#snippet children(Maintenance)}<Maintenance/>{/snippet}
          </Deferred>
        {:else if ws.route.admin === 'Test files'}
          <Deferred label="test files" load={() => import('./TestFiles.svelte')}>
            {#snippet children(TestFiles)}<TestFiles/>{/snippet}
          </Deferred>
        {:else if ws.route.admin === 'Import from v1' && ws.data.is_owner}
          <Deferred label="the importer" load={() => import('./LegacyImport.svelte')}>
            {#snippet children(LegacyImport)}<LegacyImport/>{/snippet}
          </Deferred>
        {:else if ws.route.admin === 'Worktrees' || ws.route.admin === 'Dependencies' || ws.route.admin === 'Services'}
          {const view = $derived(ws.route.admin)}
          <Deferred label="Admin" load={() => import('./Admin.svelte')}>
            {#snippet children(Admin)}<Admin {view}/>{/snippet}
          </Deferred>
        {:else}
          {const view = $derived(ws.route.admin === 'Add-ons' || (ws.route.admin === 'Server' && ws.data.is_owner)
            ? ws.route.admin : 'Environments')}
          <Deferred label="environments" load={() => import('./Environments.svelte')}>
            {#snippet children(Environments)}<Environments {view}/>{/snippet}
          </Deferred>
        {/if}
      {:else if ws.route.tab === 'Decisions'}
        <Decisions/>
      {:else}
        <Deferred label="Settings" load={() => import('./Settings.svelte')}>
          {#snippet children(Settings)}<Settings/>{/snippet}
        </Deferred>
      {/if}
    {/key}
    {#if ws.route.output}
      {#key ws.route.output}
        <Deferred label="Output" load={() => import('./Viewer.svelte')} close={() => ws.closeOutput()}>
          {#snippet children(Viewer)}<Viewer output={ws.output}/>{/snippet}
        </Deferred>
      {/key}
    {/if}
  {/if}
  {#if devOps && !ws.loading && !ws.error}
    <Deferred label="DevOps" load={() => import('./DevOps.svelte')}>
      {#snippet children(DevOps)}<DevOps/>{/snippet}
    </Deferred>
  {/if}
</div>

{#if navigation}
  {#key preview}
  <NavigationDrawer {preview} close={() => navigation = false}
    add={() => { navigation = false; adding = true }}
    invite={() => { navigation = false; invitations = true }}/>
  {/key}
{/if}

{#if checking && canCheck}
  <Dialog title="Check in" drawer close={() => checking = false}>
    {#snippet actions()}
      <button class="icon" aria-label="Refresh check-in" title="Refresh check-in" onclick={() => { void ws.refresh(); attention.refresh(true) }}>
        <RefreshCw size={16}/>
      </button>
    {/snippet}
    <Deferred label="check-in" inline load={() => import('./CheckIn.svelte')}>
      {#snippet children(CheckIn)}<CheckIn {visit} leave={() => checking = false} research={n => { checking = false; ws.navigate({ research: '1', run: String(n) }) }}/>{/snippet}
    </Deferred>
  </Dialog>
{/if}
{#if adding}
  <Dialog title="Add project" close={() => adding = false}>
    <ProjectForm cancel={() => adding = false}/>
  </Dialog>
{/if}
{#if invitations}
  <Dialog title="Project invitations" close={() => invitations = false}>
    <Invitations close={() => invitations = false}/>
  </Dialog>
{/if}
{#if connections && ws.data?.is_owner}
  <Dialog title="Connections" close={() => connections = false}>
    <Deferred label="connections" inline load={() => import('./Connections.svelte')}>
      {#snippet children(Connections)}<Connections/>{/snippet}
    </Deferred>
  </Dialog>
{/if}

<style>
  /* --project-rail: the column the rail takes from the page below the header. */
  .shell { --project-rail: 0px; display: flex; flex-direction: column; height: 100%; padding-left: var(--project-rail) }
  .shell > header { margin-left: calc(var(--project-rail) * -1) }
  .railed { --project-rail: 25px }
  .project-rail {
    position: fixed; inset: var(--header-height) auto 0 0; width: 25px; padding: 0;
    background: var(--rail); border-right: 1px solid var(--line); z-index: 3;
  }
  .project-rail::before { content: ''; width: 7.5px; height: 46px; border-radius: 5px; background: var(--line-2) }
  .project-rail:hover::before, .project-rail:focus-visible::before { background: var(--blue-text) }
  .project-rail:focus-visible { outline-offset: -2px }
  /* On a touch screen and in a window as narrow as a phone the rail lies over the edge and takes no column. */
  @media (pointer: coarse), (max-width: 600px) {
    .railed { --project-rail: 0px }
    .project-rail { width: 14px; background: transparent; border: 0 }
  }
  header {
    flex: none;
    display: grid;
    grid-template-columns: minmax(0,1fr) auto;
    align-items: center;
    gap: 20px;
    padding: 0 var(--gutter);
    height: var(--header-height);
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    position: relative;
    z-index: 4;
  }
  .workspace { grid-template-columns: minmax(0,1fr) max-content minmax(0,1fr) }
  /* The lockup, NEXT included, then the project after a slash. */
  .brand {
    justify-self: start; justify-content: flex-start; gap: 0; max-width: 100%; min-width: 0; height: 44px;
    border-radius: 9px; text-align: left; white-space: nowrap; color: var(--ink);
  }
  .brand :global(.dot) { position: absolute; top: -2px; right: -3px; box-shadow: 0 0 0 2px var(--bg) }
  .brand :global(.dot.none) { box-shadow: inset 0 0 0 1.5px var(--faint), 0 0 0 2px var(--bg) }
  .slash { flex: none; color: var(--line-2); font-size: 18px; font-weight: 300; margin: 0 10px 0 12px }
  .current-name { color: var(--dim); font-size: 14px; font-weight: 500 }
  .brand:hover .current-name { color: var(--ink) }
  nav {
    display: flex; align-items: stretch; height: var(--header-height); gap: clamp(12px, 1.8vw, 26px); margin: auto;
    max-width: 100%; overflow-x: auto; scrollbar-width: none;
  }
  .more > :global(.nav-item.active) { color: var(--ink) }
  .more > :global(.nav-item.active)::after {
    content: ""; position: absolute; left: 0; right: 0; bottom: -1px; height: 2px; background: var(--blue); border-radius: 2px 2px 0 0;
  }
  nav :global(.nav-item[aria-current] > svg) { color: var(--blue-text) }
  .count {
    flex: none;
    min-width: 16px;
    padding: 2px 4px;
    color: var(--blue-text);
    background: var(--selection);
    border-radius: 6px;
    font: 500 10px/1 var(--mono);
    letter-spacing: 0;
  }
  .tools { grid-column: 2; min-width: 0; gap: 10px; justify-content: flex-end }
  .workspace .tools { grid-column: 3 }
  .loading { display: inline-flex; align-items: center; gap: 10px; font-size: 13px }
  .welcome > :global(.page-content) { margin-block: auto }
  .pending p { font-size: 13px; margin: 8px 0 24px; overflow-wrap: anywhere }
  .menu {
    position: absolute;
    right: 0;
    top: calc(100% + 9px);
    width: min(310px, 92vw);
    padding: 6px;
    border-radius: var(--card-radius);
    background: var(--raised);
    border: 1px solid var(--line-2);
    box-shadow: var(--lit), var(--lift-2);
  }
  .menu button { width: 100%; padding: 9px 10px; justify-content: flex-start; gap: 10px; text-align: left; font-size: 13px; border-radius: 8px }
  .menu button:hover { background: var(--hover) }
  .welcome { flex: 1; display: flex; overflow: auto; padding: var(--section-gap) var(--gutter) }
  .welcome[hidden] { display: none }
  .setup {
    display: grid;
    grid-template-columns: minmax(0, .8fr) minmax(0, 1fr);
    gap: var(--section-gap);
    align-items: center;
  }
  .intro { text-align: center; padding-bottom: 48px }
  .accounts { margin-top: 18px; justify-content: center }
  .art { width: min(100%, 340px); margin-inline: auto }
  .intro p { color: var(--dim); max-width: 335px; margin: 12px auto 0; line-height: 1.55; font-size: 15px }
  .setup :global(.first-project) { padding: clamp(20px, 2.7vw, 32px) }
  .setup :global(.first-project > h2) { margin-bottom: 22px }
  .empty :global(.btn + .btn) { margin-left: 8px }
  @media (min-width: 781px) and (max-height: 890px) {
    .setup :global(.first-project) { padding: 22px 26px }
    .setup :global(.first-project > h2) { margin-bottom: 15px }
    .setup :global(.fields) { gap: 13px }
    .setup :global(.field) { gap: 5px }
  }
  @media (max-width: 1530px) {
    .tools { gap: 7px }
  }
  @media (max-width: 1230px) {
    header { gap: 12px }
    .slash { margin: 0 7px 0 9px }
  }
  @media (max-width: 780px) {
    .setup { grid-template-columns: minmax(0,1fr) }
    .intro { padding: 0 }
    .art { width: 170px; margin: 0 auto }
    .welcome { padding: 14px }
  }
  @media (max-width: 960px) {
    header, .workspace { grid-template-columns: minmax(0,1fr) max-content; gap: 0 8px; height: auto }
    .brand { grid-area: 1 / 1; height: 49px }
    .current-name { font-size: 13px }
    .tools, .workspace .tools { grid-area: 1 / 2; justify-self: end }
    nav { grid-column: 1 / -1; grid-row: 2; width: 100%; margin: 0; height: 39px; justify-content: space-between; gap: 20px }
    nav :global(.nav-item) { font-size: 10px; padding: 0; letter-spacing: .09em }
    nav .count { display: none }
    .menu { top: calc(100% + 5px); z-index: 1 }
  }
  .condensed { overflow: visible; gap: 6px }
  .condensed > :global(.nav-item), .more { flex: 1 }
  .more { position: relative; display: flex; justify-content: flex-end }
  .more > :global(.nav-item) { width: 100% }
  .more .menu { width: min(222px, 90vw) }
  .more .menu button { min-height: 40px }
  @media (max-width: 389px) {
    .condensed :global(.nav-item > svg) { display: none }
  }
  @media (max-width: 460px) {
    .tools { gap: 4px }
    .tools :global(.check-in) { padding-inline: 10px; gap: 5px }
  }
  @media (max-width: 359px) {
    .tools :global(.check-in svg) { display: none }
  }
</style>
