<script lang="ts">
  import { onMount } from 'svelte'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import Columns3 from '@lucide/svelte/icons/columns-3'
  import BookCheck from '@lucide/svelte/icons/book-check'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import Ellipsis from '@lucide/svelte/icons/ellipsis'
  import LoaderCircle from '@lucide/svelte/icons/loader-circle'
  import Unplug from '@lucide/svelte/icons/unplug'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import { active, type CheckItem } from './api'
  import { sprintStatus } from './jobs'
  import { workspace as ws, tabs, type Tab } from './workspace.svelte'
  import { ops } from './ops.svelte'
  import { compact } from './viewport.svelte'
  import ProjectForm from './ProjectForm.svelte'
  import HelpLink from './HelpLink.svelte'
  import Invitations from './Invitations.svelte'
  import Server from '@lucide/svelte/icons/server'
  import Dialog from './Dialog.svelte'
  import Deferred from './Deferred.svelte'
  import Stack from './Stack.svelte'
  import Chats from './Chats.svelte'
  import StartSprint from './StartSprint.svelte'
  import { devSetup } from './devSetup.svelte'
  import Decisions from './Decisions.svelte'
  import NavigationDrawer from './NavigationDrawer.svelte'
  import Badge from './Badge.svelte'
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
  let devOps = $derived(ws.data?.is_owner && !!ws.route.ops)
  let showWorkspace = $derived(!!ws.project && !devOps && !ws.route.global && !ws.route.research)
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
  let navigation = $state(false)
  // The drawer's dot and badges follow workspace state; the open drawer reads at once.
  $effect(() => {
    if (ws.receivedAt && ws.data && !ws.stale) attention.refresh(navigation)
  })
  let drawerLevel = $derived(attention.levels.drawer)
  let projectSettings = $derived((ws.project && attention.levels.projectSettings[ws.project.id]) || 'none')
  let adding = $state(false)
  let connections = $state(false)
  let invitations = $state(false)
  let checking = $state(false)
  let canCheck = $derived(!!ws.data && (ws.data.is_owner || ws.data.projects.length > 0))
  let questions = $derived(ws.stale ? 0 : ws.data?.questions ?? 0)
  let chatView = $state(0)
  function trayCheckIn() {
    // Restoring a hidden window can put the workspace into reconnecting
    // state. CheckIn waits for fresh data before displaying any rows.
    if (canCheck && !ws.loading && !ws.error && !document.querySelector('dialog[open]')) checking = true
  }
  function visit(item: CheckItem, review = false) {
    checking = false
    if (item.role === 'OPS') {
      ops.visit(item.conversation_id)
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
    const stop = ws.start()
    const stopAttention = attention.start()
    // On a direct link, load the selected page alongside the workspace data.
    // Deferred handles failures and retries once the workspace is ready.
    if (planningTabs.includes(ws.route.tab) && !ws.route.outputs) void loadPlanning().catch(() => {})
    window.addEventListener('subfloor:check-in', trayCheckIn)
    return () => {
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

<div class="shell" style:--search-width={showWorkspace && tabsWidth ? tabsWidth * .618 + 'px' : undefined}>
  <header class={{workspace: showWorkspace}}>
    <button class="brand row" id="workspace-home" aria-haspopup="dialog" aria-expanded={navigation}
      aria-label={showWorkspace ? 'Switch project, current project ' + ws.project!.name : 'Open navigation'}
      aria-describedby={ws.data?.invitations.length ? 'navigation-status navigation-invitations' : 'navigation-status'}
      title={(showWorkspace ? 'Open navigation · ' + ws.project!.name : 'Open navigation') + ' · ' + levelLabels[drawerLevel]}
      onclick={() => navigation = true}>
      <span class="mark">
        <img src="/mark.svg" width="27" height="27" alt=""/>
        <Badge level={drawerLevel} decorative/>
      </span>
      <span id="navigation-status" hidden>{levelLabels[drawerLevel]}</span>
      <span class="brand-label">
        <span class="product">Subfloor <b>Next</b></span>
        {#if showWorkspace}<small class="current-name truncate">{ws.project!.name}</small>{/if}
      </span>
      {#if ws.data?.invitations.length}
        <span class="count" aria-hidden="true">{ws.data.invitations.length}</span>
        <span id="navigation-invitations" hidden>{ws.data.invitations.length} pending invitations</span>
      {/if}
    </button>
    {#if showWorkspace && ws.data}
      <nav class={{ condensed: compact.current }} aria-label="Workspace" bind:clientWidth={tabsWidth}>
        {#each compact.current ? primary : visibleTabs as tab}
          {const Icon = $derived(icons[tab])}
          <button aria-current={ws.route.tab === tab ? 'page' : undefined} onclick={() => navigate(tab)}
            aria-describedby={tab === 'Settings' && projectSettings !== 'none' ? 'project-settings-status' : undefined}>
            <Icon size={15}/>{tab}
            {#if tab === 'Settings' && projectSettings !== 'none'}<Badge kind="settings" size="inline" level={projectSettings} decorative/>{/if}
            {#if tab === 'Sprints' && liveCount}
              <span class="count" aria-hidden="true">{liveCount}</span>
            {/if}
          </button>
        {/each}
        {#if compact.current}
          <div class="more" bind:this={moreMenu}>
            <button class={{ active: !primary.includes(ws.route.tab) }} aria-label="More pages" aria-expanded={more}
              onclick={() => more = !more}><Ellipsis size={15}/>{primary.includes(ws.route.tab) ? 'More' : ws.route.tab}
              {#if projectSettings !== 'none' && !primary.includes('Settings') && ws.route.tab !== 'Settings'}<Badge kind="settings" size="inline" level={projectSettings} decorative/>{/if}</button>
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
        <button class={['check-in', {waiting: questions > 0}]} aria-label="Check in" aria-haspopup="dialog"
          aria-expanded={checking} aria-describedby={questions ? 'question-count' : undefined}
          title="Check in on this server" onclick={() => checking = true}>
          <MessageCircleQuestionMark size={17}/> Check in
          {#if questions}<span>{questions}</span>{/if}
        </button>
        <span hidden id="question-count">{questions} {questions === 1 ? 'question' : 'questions'}</span>
      {/if}
      {#if ws.data}<Usage showUsage={showWorkspace}/>{/if}
    </div>
  </header>

  {#if ws.error && !ws.loading}
    <main class="center">
      <div class="empty">
        <Unplug size={32} class="warn"/>
        <h2>Couldn’t load your workspace</h2>
        <p role="alert">{ws.error}</p>
        <button class="btn" onclick={() => ws.refresh()}>Try again</button>
        {#if ws.route.project || ws.route.conversation || ws.route.review || ws.route.output}
          <button class="btn" onclick={() => ws.switchProject()}>All projects</button>
        {/if}
      </div>
    </main>
  {:else if ws.loading || !ws.data}
    <main class="center"><span class="row dim"><LoaderCircle size={19} class="spin"/> Loading workspace…</span></main>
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
        <div class="setup">
          <div class="intro">
            <div class="art"><Stack/></div>
            <h1>Welcome to Subfloor</h1>
            <p>Ask about your code, make changes and review the results.</p>
            <div class="accounts row wrap">
              <button class="btn" onclick={() => ws.devOps()}><MessagesSquare size={15}/> DevOps</button>
              <button class="btn" onclick={() => connections = true}><Server size={15}/> Check connections</button>
              <HelpLink page="workspace" section="start-the-server-and-connect-an-account" label="Setup guide"/>
            </div>
          </div>
          <div class="surface form">
            <h2>Add your first project</h2>
            <ProjectForm/>
          </div>
        </div>
      {:else if ws.data.invitations.length}
        <div class="pending">
          <h1>Project invitations</h1>
          <p class="dim">Signed in as {ws.data.user}</p>
          <Invitations/>
        </div>
      {:else}
        <div class="empty">
          <Stack/>
          <h2>No projects available</h2>
          <p>Ask a project admin to invite <strong>{ws.data.user}</strong>.
            <HelpLink page="tailscale" section="invite-collaborators"/></p>
        </div>
      {/if}
    </main>
  {:else if !devOps}
    {#key ws.data.delivery_defaults?.grant ?? ws.project.id}
      {#if devSetup.paused?.sprint}
        {const paused = $derived(devSetup.paused.sprint)}
        <StartSprint resume={paused} conversation={paused.conversation} featureId={paused.featureId}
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
        {#if ws.route.admin === 'Maintenance' && ws.data.can_maintain}
          <Deferred label="maintenance" load={() => import('./Maintenance.svelte')}>
            {#snippet children(Maintenance)}<Maintenance/>{/snippet}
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
  <NavigationDrawer close={() => navigation = false}
    add={() => { navigation = false; adding = true }}
    invite={() => { navigation = false; invitations = true }}/>
{/if}

{#if checking && canCheck}
  <Dialog title="Check in" drawer close={() => checking = false}>
    {#snippet actions()}
      <button class="icon" aria-label="Refresh check-in" title="Refresh check-in" onclick={() => ws.refresh()}>
        <RefreshCw size={16}/>
      </button>
    {/snippet}
    <Deferred label="check-in" inline load={() => import('./CheckIn.svelte')}>
      {#snippet children(CheckIn)}<CheckIn {visit} research={n => { checking = false; ws.navigate({ research: '1', run: String(n) }) }}/>{/snippet}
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
  .shell { display: flex; flex-direction: column; height: 100% }
  header {
    flex: none;
    display: grid;
    grid-template-columns: minmax(0,1fr) auto;
    align-items: center;
    gap: 20px;
    padding: 0 var(--gutter);
    min-height: 55px;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    position: relative;
    z-index: 4;
  }
  .workspace { grid-template-columns: minmax(0,1fr) max-content minmax(0,1fr) }
  .brand {
    white-space: nowrap; gap: 10px; font-size: 17px; font-weight: 640; letter-spacing: -.03em;
    justify-self: start; justify-content: flex-start; max-width: 100%; height: 45px; border-radius: 8px; text-align: left;
  }
  .brand:hover { color: var(--accent) }
  .brand img { flex: none; display: block }
  .mark { position: relative; flex: none }
  .mark :global(.dot) { position: absolute; top: -1px; right: -1px; box-shadow: 0 0 0 2px var(--bg) }
  .mark :global(.dot.none) { box-shadow: inset 0 0 0 1.5px var(--muted), 0 0 0 2px var(--bg) }
  .brand-label { display: grid; min-width: 0; line-height: 1.2 }
  .product { overflow: hidden; text-overflow: ellipsis }
  .brand b { font-weight: 440; color: var(--dim) }
  .current-name { color: var(--dim); font-size: 11px; font-weight: 450; margin-top: 3px; letter-spacing: normal }
  nav { display: flex; height: 55px; gap: clamp(9px, 1.25vw, 25px); margin: auto; max-width: 100%; overflow-x: auto; scrollbar-width: none }
  nav button {
    flex: none; font-size: 11px;
    text-transform: uppercase;
    color: var(--dim);
    letter-spacing: .105em;
    font-weight: 560;
    position: relative;
    padding: 0 3px;
  }
  nav button:hover, nav button[aria-current], .more > button.active { color: var(--ink) }
  nav > button[aria-current]::after, .more > button.active::after {
    content: "";
    background: var(--accent);
    height: 2px;
    position: absolute;
    inset: auto 0 0;
  }
  nav button[aria-current] > :global(svg) { color: var(--accent) }
  .count {
    flex: none;
    min-width: 16px;
    padding: 1px 4px;
    color: var(--accent);
    background: var(--selection);
    border-radius: 6px;
    font: 10px var(--mono);
  }
  .tools { grid-column: 2; min-width: 0; gap: 10px; justify-content: flex-end }
  .workspace .tools { grid-column: 3 }
  .check-in {
    flex: none; white-space: nowrap; border-radius: 8px; padding: 0 8px; height: 34px;
    color: var(--soft); font-size: 12.5px; font-weight: 500; gap: 6px;
  }
  .check-in:hover { background: var(--hover); color: var(--ink) }
  /* Questions wait on the operator: the amber notification level. */
  .check-in.waiting { color: var(--amber); background: color-mix(in srgb, var(--amber) 13%, transparent) }
  .check-in.waiting:hover { box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--amber) 45%, transparent) }
  .check-in span {
    min-width: 17px; padding: 1px 4px; background: var(--amber); color: var(--canvas);
    border-radius: 6px; font: 600 11px var(--mono);
  }
  .pending { width: min(100%,520px); margin: auto }
  .pending p { font-size: 13px; margin: 8px 0 24px; overflow-wrap: anywhere }
  .menu {
    position: absolute;
    right: 0;
    top: calc(100% + 9px);
    width: min(310px, 92vw);
    padding: 6px;
    border-radius: 12px;
    background: var(--raised);
    border: 1px solid var(--edge);
    box-shadow: var(--shadow);
  }
  .menu button { width: 100%; padding: 9px 10px; justify-content: flex-start; gap: 10px; text-align: left; font-size: 13px; border-radius: 7px }
  .menu button:hover { background: var(--hover) }
  .welcome { flex: 1; display: flex; overflow: auto; padding: var(--section-gap) var(--gutter) }
  .welcome[hidden] { display: none }
  .setup {
    width: 100%;
    margin: auto;
    display: grid;
    grid-template-columns: minmax(0, .8fr) minmax(0, 1fr);
    gap: var(--section-gap);
    align-items: center;
  }
  .intro { text-align: center; padding-bottom: 48px }
  .accounts { margin-top: 16px; justify-content: center }
  .art { width: min(100%, 340px); margin-inline: auto }
  .intro h1 { font-size: 28px }
  .intro p { color: var(--dim); max-width: 335px; margin: 12px auto 0; line-height: 1.65 }
  .form { padding: clamp(20px, 2.7vw, 32px) }
  .form h2 { margin-bottom: 22px; font-size: 20px }
  .empty .btn + .btn { margin-left: 8px }
  @media (min-width: 781px) and (max-height: 890px) {
    .form { padding: 22px 26px }
    .form h2 { margin-bottom: 15px }
    .form :global(.fields) { gap: 13px }
    .form :global(.field) { gap: 5px }
  }
  @media (max-width: 1530px) {
    .tools { gap: 7px }
  }
  @media (min-width: 961px) and (max-width: 1530px) {
    .workspace:has(.count, .check-in.waiting) nav { gap: 6px }
  }
  @media (max-width: 1410px) {
    nav button > :global(svg) { display: none }
  }
  @media (max-width: 1230px) {
    header { gap: 12px }
    .workspace .brand b { display: none }
    nav { gap: 10px }
  }
  @media (max-width: 780px) {
    .setup { grid-template-columns: minmax(0,1fr) }
    .intro { padding: 0 }
    .intro h1 { font-size: 24px }
    .art { width: 170px; margin: 0 auto }
    .welcome { padding: 14px }
  }
  @media (max-width: 960px) {
    header, .workspace { grid-template-columns: minmax(0,1fr) max-content; gap: 0 8px }
    .brand { grid-area: 1 / 1; font-size: 15px; height: 49px; gap: 7px }
    .brand img { width: 23px; height: 23px }
    .tools, .workspace .tools { grid-area: 1 / 2; justify-self: end }
    .check-in { height: 36px }
    nav { grid-column: 1 / -1; grid-row: 2; width: 100%; margin: 0; height: 39px; justify-content: space-between; gap: 20px }
    nav button { font-size: 10px; padding: 0; letter-spacing: .07em }
    nav .count { display: none }
    .menu { top: calc(100% + 5px); z-index: 1 }
  }
  .condensed { overflow: visible; gap: 6px }
  .condensed > button, .more { flex: 1 }
  .more { position: relative; display: flex; justify-content: flex-end }
  .more > button { width: 100% }
  .more .menu { width: min(222px, 90vw) }
  .more .menu button { text-transform: none; letter-spacing: normal; font-size: 13px; min-height: 40px }
  .more .menu button > :global(svg) { display: inline }
  @media (min-width: 390px) {
    .condensed button > :global(svg) { display: inline }
  }
  @media (max-width: 460px) {
    .tools { gap: 4px }
    .check-in { padding-inline: 6px; gap: 5px }
  }
  @media (max-width: 359px) {
    .check-in :global(svg) { display: none }
  }
</style>
