<script lang="ts">
  import { Button, Card, Picker, Status } from './lib/ui'
  import { combine, machineState } from './statusMap'
  import { onMount, untrack, type ComponentProps } from 'svelte'
  import Plus from '@lucide/svelte/icons/plus'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Monitor from '@lucide/svelte/icons/monitor'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import { hasDraft, setupDraft } from './drafts'
  import Network from '@lucide/svelte/icons/network'
  import Blocks from '@lucide/svelte/icons/blocks'
  import WorkspacePage from './WorkspacePage.svelte'
  import AdminNav from './AdminNav.svelte'
  import HelpLink from './HelpLink.svelte'
  import MachineWork from './MachineWork.svelte'
  import TestBox from './TestBox.svelte'
  import TrustCard from './TrustCard.svelte'
  import { trust } from './trust.svelte'
  import PackCard from './PackCard.svelte'
  import ComponentLines from './ComponentLines.svelte'
  import MachineRequest from './MachineRequest.svelte'
  import MachineFit from './MachineFit.svelte'
  import MachineRequestEditor from './MachineRequestEditor.svelte'
  import OutputStorage from './OutputStorage.svelte'
  import EnvironmentEditor from './EnvironmentEditor.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import { api, ApiError, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { matches } from './search'
  import { platforms, kinds, expired, ready, requirements, forDev, offBetweenRuns, type EnvironmentView, type Environment, type RequestChange,
    type Machine, type Fleet, type Inventory, type Pack, type Registration, type ServerMachine } from './environments'

  let { view, globalPool = false }: { view: EnvironmentView; globalPool?: boolean } = $props()
  const endpoint = '/projects/' + ws.project?.id + '/environments'
  const icons = { local: Monitor, tailscale: Network }
  const systems = ['linux', 'windows', 'macos'] as const
  let edit = $state.raw<ComponentProps<typeof EnvironmentEditor>['edit']>()
  let change = $state.raw<RequestChange>()
  let requests = $state.raw<Fleet['requests']>([])
  let notice = $state('')
  let inventory = $state.raw<Inventory>()
  let machines = $state.raw<ServerMachine[]>([])
  let serverPacks = $state.raw<Pack[]>([])
  let asOf = $state('')
  let query = $state('')
  let connection = $state<keyof typeof kinds | ''>('')
  let system = $state<(typeof systems)[number] | ''>('')
  let checking = $state('')
  let testing = $state<{ id: string; pack: string; error?: string }>()
  let busy = $state(false)
  let now = $state(Date.now())
  let error = $state('')
  let owner = $derived(ws.data!.is_owner)
  let loaded = $derived(view === 'Server' ? !!asOf : !!inventory)
  let targets = $derived(inventory?.environments ?? [])
  let packs = $derived(inventory?.packs ?? [])
  let unassigned = $derived(machines.filter(m => (!m.pooled || m.box?.live) && !targets.some(t => t.id === m.id)))
  let pool = $derived((inventory?.boxes ?? []).filter(m => (!connection || connection === 'tailscale') &&
    matches(query, m.name, platforms[m.platform], 'Shared test boxes', m.box.mode, ...(m.box.capabilities ?? []))))
  let selected = $derived(ws.route.target ? targets.find(t => t.id === ws.route.target) : targets.find(t => t.active))
  let showing = $derived(targets.filter(t => visible(t, t.verify, t.live_drive, ...t.packs,
    ...(t.named_checks ?? []).map(c => c.label))))
  let compareProject = $state<string>()
  let comparison = $derived(globalPool ? compareProject : view === 'Server' ? ws.route.target : undefined)
  function compare(id?: string) {
    if (globalPool) compareProject = id
    else ws.navigate({ target: id })
  }
  let boxes = $derived(machines.filter(m => !!m.box))
  let attention = $derived(machines.filter(m => m.box?.state === 'needs_look' || m.box?.live === false || m.box?.missing?.length))
  let machineFilters = $derived({
    '': 'All machines · ' + machines.length,
    pool: 'Shared test boxes · ' + boxes.length,
    attention: 'Needs attention · ' + attention.length,
    paused: 'Paused · ' + machines.filter(m => m.paused).length,
  })
  let filter = $state<keyof typeof machineFilters>('')
  let comparing = $derived(requests.find(r => r.project_id === comparison))
  let choices = $derived(new Map(comparing?.matches.map(match => [match.id, match])))
  let fleet = $derived(machines.filter(m => (!comparison || choices.has(m.id)) &&
    (!globalPool || comparison || !filter || (filter === 'pool' ? !!m.box : filter === 'paused' ? m.paused : attention.includes(m))) &&
    (!system || m.platform === system) &&
    visible(m, m.runner, ...(m.box?.capabilities ?? []), ...m.projects.flatMap(p => [p.name, ...p.packs])))
    .sort((a,b) => globalPool ? Number(!!b.box) - Number(!!a.box) : 0))
  let catalog = $derived(packs.filter(p => matches(query, p.name, p.summary, p.id, ...p.platforms))
    .sort((a, b) => selected ? Number(b.platforms.includes(selected.platform)) - Number(a.platforms.includes(selected.platform)) : 0))
  let title = $derived(view === 'Server' ? 'Server machines' : 'Project admin')
  function visible(m: Machine, ...extra: string[]) {
    return (!connection || m.kind === connection) &&
      matches(query, m.name, kinds[m.kind], m.address, platforms[m.platform], m.paused ? 'paused ' + m.pause_note : '', ...extra)
  }

  $effect(() => {
    void view
    void comparison
    query = ''
    connection = ''
    system = ''
  })

  function display(server: Fleet) {
    machines = server.machines
    serverPacks = server.packs
    requests = server.requests
    asOf = server.as_of
    now = Date.now()
  }

  async function add(platform?: Registration['platform']) {
    if (busy || !owner) return
    busy = true
    error = ''
    try {
      machines = (await api<Fleet>('/machines')).machines
      edit = { action: 'add', platform }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }

  // Read counts without probing runners. Bind owner actions to this exact reading.
  async function assignments(source?: ServerMachine, action?: 'machine' | 'maintenance') {
    if (busy || !owner) return
    busy = true
    error = ''
    try {
      display(await api<Fleet>('/machines'))
      if (!source || !action || view !== 'Server') return
      const machine = machines.find(m => m.id === source.id)
      if (!machine || machine.revision !== source.revision || machine.pause_revision !== source.pause_revision) {
        error = 'This machine changed. Review the refreshed assignments and try again.'
        return
      }
      edit = { action, machine, asOf }
    } catch (e) { error = message(e) }
    finally { busy = false }
  }

  async function read(server: boolean) {
    if (server) display(await api<Fleet>('/machines'))
    else inventory = await api<Inventory>(endpoint)
    now = Date.now()
  }

  // A background reload leaves the buttons active, or a click at that moment is lost.
  async function refresh(mode: 'stale' | 'all' | 'reload' | 'background' | 'one', id?: string) {
    if (busy) return
    const background = mode === 'background'
    if (!background) busy = true
    error = ''
    try {
      const server = view === 'Server' && owner
      await read(server)
      const items = server ? machines : targets
      for (const machine of items) {
        if (background || mode === 'reload' || (mode === 'one' && id !== machine.id)) continue
        if (mode === 'stale' && !expired(machine.checked_at, now)) continue
        checking = machine.id
        const url = server ? '/machines' : endpoint
        try {
          await api(url + '/' + machine.id + '/check', {})
          if (testing?.id === machine.id) testing = undefined
        } catch (e) { error = machine.name + ' · ' + message(e) }
      }
      // Recompute readiness for every project sharing this observation.
      if (!background && checking) await read(server)
    } catch (e) { error = message(e) }
    finally { if (!background) { checking = ''; busy = false } }
  }

  async function testSetup(target: Environment, pack: string) {
    if (busy) return
    const id = target.id
    testing = { id, pack }
    busy = true
    error = ''
    let failure = ''
    try {
      await api(endpoint + '/' + id + '/test', {
        pack, revision: target.settings_revision, machine_revision: target.revision,
      }, AbortSignal.timeout(600_000))
    } catch (e) {
      failure = message(e)
      if (e instanceof ApiError && [403, 404].includes(e.status)) void ws.refresh()
    }
    // A rejection can mean the connection, settings or permissions changed.
    try { await read(false) }
    catch (e) { failure ||= message(e) }
    testing = failure ? { id, pack, error: failure } : undefined
    busy = false
  }

  function saved(id: string, added: boolean) {
    const isMachine = edit?.action === 'machine'
    if (edit?.action !== 'maintenance') {
      query = ''
      connection = ''
      system = ''
    }
    edit = undefined
    testing = undefined
    if (added && view === 'Add-ons') ws.navigate({ target: id })
    void ws.refresh()
    void refresh(added || isMachine ? 'one' : 'reload', id)
  }
  function addons(target: Environment) {
    ws.navigate({ admin: 'Add-ons', target: target.id })
  }
  function close(stale: boolean) {
    const reload = edit?.action === 'maintenance' || edit?.action === 'pack'
    edit = undefined
    if (reload || stale) void refresh('reload')
  }
  function closeRequest(saved = false) {
    if (saved && change && 'request' in change) {
      notice = change.action === 'offer' ? change.machine.name + ' attached to ' + change.request.project_name + '. The active dev target is unchanged.'
        : 'Answer sent to ' + change.request.project_name + '.'
      if (comparison) compare()
    }
    change = undefined
    void refresh('reload')
  }
  // A proposed connection, or the owner's answer from another screen.
  $effect(() => { if (ws.receivedAt && view === 'Server') untrack(() => void trust.read()) })
  onMount(() => {
    void refresh(view === 'Server' ? 'reload' : 'stale')
    const reload = () => { if (!edit && !change && !busy) void refresh('background') }
    window.addEventListener('focus', reload)
    return () => window.removeEventListener('focus', reload)
  })
  $effect(() => {
    const timer = setInterval(() => { now = Date.now() }, 1000)
    return () => clearInterval(timer)
  })
  // Follow host work until it ends. Background reads never probe a guest.
  let hostWorking = $derived([...targets, ...machines].some(m =>
    m.box?.devops || m.box?.upkeep || m.components?.some(line => line.label === 'Installing')) ||
    inventory?.boxes?.some(m => m.box.devops))
  $effect(() => {
    if (!hostWorking) return
    const timer = setInterval(() => { if (!edit && !change && !busy) void refresh('background') }, 3000)
    return () => clearInterval(timer)
  })
  let context = $derived([view, ws.project?.environment_revision, ws.project?.dev_paused].join('/'))
  let revision = untrack(() => context)
  $effect(() => {
    if (context !== revision && !edit && !change && !busy) {
      revision = context
      notice = ''
      void refresh('background')
    }
  })
</script>

{#snippet identity(m: Machine, active = false, runner = '')}
  {const Icon = $derived(icons[m.kind])}
  <div class="row identity">
    <span class="device"><Icon size={20}/></span>
    <div class="grow">
      <div class="row wrap">
        <h2>{m.name}</h2>
        {#if active}<span class="chip">Active dev</span>{/if}
      </div>
      <span class="small dim">{kinds[m.kind]} · {platforms[m.platform]}{m.address ? ' · ' + m.address : ''}{runner ? ' · ' + runner : ''}</span>
    </div>
  </div>
{/snippet}

{#snippet availability(m: Machine, state: ReturnType<typeof ready> | undefined)}
  {const stale = $derived(expired(m.checked_at, now))}
  {const available = $derived(stale ? null : m.observation?.available)}
  {const dev = $derived(forDev(m))}
  {const off = $derived(offBetweenRuns(m))}
  <div class="health">
    <div class="row wrap">
      {const reach = $derived(checking === m.id ? 'Checking…' : off ? 'Off between runs'
        : available && m.box?.live && !m.observation?.runner ? 'Online on Tailscale'
        : available ? 'Available' : available === false ? 'Offline' : 'Unknown')}
      {const setup = $derived(state && dev ? (state.ready ? (m.paused || off ? 'Setup ready' : 'Ready')
        : off ? 'Setup unverified' : stale ? 'Check needed' : 'Not ready')
        : m.paused && view === 'Server' && !comparison ? 'New work paused' : '')}
      <!-- One status for the machine: the more serious of the two facts is drawn, both are written. -->
      {const health = $derived(combine([machineState(off ? null : available, checking === m.id), reach],
        setup && [state?.ready && dev ? 'done' : 'warning', setup]))}
      <strong class="st-written">
        {#if health}<Status state={health.state} live={false} decorative/>{/if}
        <span>{reach}</span>{#if setup}<span class="dim">·</span><span>{setup}</span>{/if}
      </strong>
    </div>
    {#if off}
      <span class="dim small">The host starts this guest automatically for tests and saved checks.</span>
    {/if}
    {#if dev && off && !stale && m.observation && (m.observation.runner || available === false)}
      <details class="dim small"><summary>Last runner check</summary>{state?.detail ?? m.observation.detail}</details>
    {:else if dev}
      <span class="dim small">{state?.detail ?? (stale ? 'Refresh to check this machine.' : m.observation?.detail)}</span>
    {/if}
    {#if view !== 'Environments' && dev}
      <div class="dim small">{stale || off ? 'Last runner' : 'Runner'} {m.observation?.runner_version || 'version unknown'} · Connection revision {m.revision}</div>
    {/if}
    {#if view === 'Server' && m.components?.length}
      <ComponentLines lines={m.components} {owner} {busy} checked={() => refresh('one', m.id)}/>
    {/if}
  </div>
{/snippet}

{#snippet probe(m: Machine)}
  <div class="row wrap checked">
    {#if m.checked_at && !comparison}
      <time class="small dim" datetime={m.checked_at} title={new Date(m.checked_at).toLocaleString()}>
        Checked {new Date(m.checked_at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
      </time>
    {/if}
    <Button aria-label={'Check ' + m.name} disabled={busy} onclick={() => refresh('one', m.id)}>Check</Button>
  </div>
{/snippet}

{#snippet setup(m: Machine)}
  {#if m.kind !== 'local' && forDev(m) && !(m.box?.live && m.platform !== 'windows')}
    <details class="small">
      <summary>Runner setup</summary>
      <p>Run as the dev account on this machine. <HelpLink page="tailscale" section="4-pair-the-dev-runner" label="How to pair the runner"/></p>
      <code>subfloor-dev-runner --pair {m.id}</code>
    </details>
  {/if}
{/snippet}

  {#snippet connections()}
    <option value="">All connections</option>
    {#each Object.entries(kinds) as [key, name]}<option value={key}>{name}</option>{/each}
  {/snippet}
  {#snippet filters()}
    {#if view === 'Add-ons'}
      <select aria-label="Add-on environment" value={selected?.id ?? ''} onchange={event => ws.navigate({ target: event.currentTarget.value })}>
        {#if !selected}<option value="" disabled>Choose environment</option>{/if}
        {#each targets as t}<option value={t.id}>{t.name}{t.active ? ' · active' : ''}</option>{/each}
      </select>
    {:else if globalPool}
      <Picker label="Filter by connection" bind:value={connection} selected={connection ? kinds[connection] : 'All connections'}>
        {@render connections()}
      </Picker>
    {:else}
      <select aria-label="Filter by connection" bind:value={connection}>
        {@render connections()}
      </select>
    {/if}
  {/snippet}
  {#snippet actions()}
    <Button class="secondary-icon" aria-label={view === 'Server' ? 'Check all machines' : 'Refresh'} disabled={busy} onclick={() => refresh('all')}>
      <RefreshCw size={14} class={busy ? 'spin' : ''}/><span class="secondary-label">{view === 'Server' ? 'Check all' : 'Refresh'}</span>
    </Button>
    {#if view === 'Server'}
      <Button title="Refresh counts and dev machine requests" disabled={busy || !loaded} onclick={() => assignments()}>Refresh counts</Button>
    {/if}
    {#if owner && view !== 'Server'}
      <Button variant="primary" class="add-environment" disabled={!inventory || busy} onclick={() => add()}>
        <Plus size={15}/> Add environment
      </Button>
    {/if}
  {/snippet}
{#snippet boxHelp()}
  <HelpLink page="admin" section="use-test-boxes" label="How shared test boxes work"/>
{/snippet}
{#snippet content()}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if !loaded}
    {#if !error}<p class="page-note">Loading environments…</p>{/if}
  {:else if view === 'Server'}
    {#if globalPool}
      {#if !boxes.length}
        <p class="page-note">No shared test boxes found. Tag a disposable guest <code>tag:sf-test</code> on Tailscale, check the test account and refresh counts.
          {@render boxHelp()}</p>
      {/if}
    {:else}
      <div class="row wrap page-note">
        <span class="grow">Manage dev machines, shared test boxes and requests.</span>
        <Button onclick={() => ws.navigate({ global: 'machines' })}>Open VM pool</Button>
        <Button onclick={() => ws.devOps()}><MessagesSquare size={15}/> DevOps</Button>
      </div>
    {/if}
    {#if notice}<p class="page-note good" role="status">{notice}</p>{/if}
    {#each trust.pending as device (device.id)}<div class="approval"><TrustCard {device}/></div>{/each}
    {#if requests.length || comparison}
      <Card as="section" pad class="requests" aria-label="Dev machine requests">
        <div class="row wrap">
          <h3 class="grow">{comparison ? 'Compare machines' : 'Dev machine requests · ' + requests.length}</h3>
          {#if comparison}
            <Button onclick={() => compare()}>Show all machines</Button>
          {/if}
        </div>
        {#each (comparison ? requests.filter(r => r === comparing) : requests) as r (r.project_id)}
          <div class="row wrap request">
            <div class="grow">
              <div class="row wrap">
                <h2>{r.project_name}</h2>
                <span>{requirements(r)}</span>
                <time class="dim small" datetime={r.requested_at} title={timestamp(r.requested_at, true)}>{timestamp(r.requested_at)}</time>
              </div>
              {#if r.note}<p class="dim">{r.note}</p>{/if}
              {#if !r.matches.length}
                <p class="warn">No additional {platforms[r.platform]} machines match.</p>
              {:else if comparing}
                <p class="dim">{r.matches.length} matching {r.matches.length === 1 ? 'machine' : 'machines'} at last refresh. Sharing reserves no capacity.</p>
              {/if}
            </div>
            <div class="actions">
              <Button disabled={busy} onclick={() => change = { action: 'block', request: r }}>Needs setup</Button>
              {#if !comparison && r.matches.length}
                <Button variant="primary" disabled={busy} onclick={() => { notice = ''; compare(r.project_id); void assignments() }}>
                  Compare machines
                </Button>
              {/if}
            </div>
          </div>
        {:else}
          <p class="dim">This request is no longer pending.</p>
        {/each}
      </Card>
    {/if}
    <div class="page-note reading">
      <span role="status">Assignments as of <time datetime={asOf}>{new Date(asOf).toLocaleString()}</time></span>
      <span>All Subfloor operators. Check outside use separately.</span>
    </div>
    {#each fleet as machine (machine.id)}
      {const match = $derived(choices.get(machine.id))}
      <Card as="article" pad aria-label={machine.name}>
        <div class="machine">
          {@render identity(machine, false, machine.runner)}
          {@render availability(machine, undefined)}
          {@render probe(machine)}
        </div>
        {#if match && !checking}<MachineFit {machine} {match} {now}/>{/if}
        <MachineWork {machine} {now} catalog={serverPacks}/>
        <TestBox {machine} owner {now} {busy} {globalPool} changed={() => refresh('reload')}/>
        <div class="actions">
          <div class="grow dim small">
            {#if machine.paused}
              {#if machine.pause_note}<strong>{machine.pause_note}</strong>{/if}
              <p>{machine.in_flight || machine.queued || machine.follow_ups ? 'Accepted work can still run.' : 'No outstanding Subfloor assignments.'}</p>
            {:else}
              {@render setup(machine)}
            {/if}
          </div>
          <div class="actions">
            <Button variant={machine.paused ? 'primary' : 'default'} disabled={busy} onclick={() => assignments(machine, 'maintenance')}>
              {machine.paused ? 'Resume' : 'Pause new work'}
            </Button>
            {#each trust.approved.filter(d => d.address.toLowerCase() === machine.address.toLowerCase()) as d (d.id)}
              <button class="link dim" disabled={busy || !!trust.busy} title={machine.box ? 'Ends the connection for checks and what runs over it. The test box stays in use.' : 'Ends the server’s connection and what runs over it. DevOps can propose it again.'}
                onclick={() => trust.decide(d, 'remove')}>Take back connection</button>
            {/each}
            {#if machine.kind !== 'local'}
              <Button disabled={busy} onclick={() => assignments(machine, 'machine')}>Edit machine</Button>
            {/if}
            {#if match && comparing}
              <Button variant="primary" disabled={busy}
                onclick={() => change = { action: 'offer', request: comparing!, machine, match, asOf }}>Offer machine</Button>
            {/if}
          </div>
        </div>
        {#if machine.paused}{@render setup(machine)}{/if}
      </Card>
    {:else}<p class="page-note">No matching machines.</p>{/each}
    {#if owner && !globalPool}<OutputStorage/>{/if}
  {:else if view === 'Environments'}
    <div class="row wrap page-note">
      <span class="grow">Builds and sprints use the active target.</span>
      <Button onclick={() => setupDraft('')}>
        <MessagesSquare size={15}/>{hasDraft('ADM') ? 'Open ADM draft' : 'Manage with ADM'}
      </Button>
      {#if inventory && !inventory.request}
        <Button variant={owner ? 'default' : 'primary'} disabled={busy}
          onclick={() => change = { action: 'request', inventory: inventory! }}>Request a dev machine</Button>
      {/if}
    </div>
    {#if inventory?.request}
      <MachineRequest {inventory} {now} {busy} change={action => change = action} reload={() => refresh('reload')}
        configure={target => edit = { action: 'edit', target }}/>
    {/if}
    {#each showing as target (target.id)}
      {const status = $derived(ready(target, packs, now))}
      <Card as="article" pad aria-label={target.name}>
        <div class="machine">
          {@render identity(target, target.active)}
          {@render availability(target, status)}
          {@render probe(target)}
        </div>
        {#if target.paused}
          <p class="warn small">New builds and sprints paused for maintenance{target.pause_note ? ' · ' + target.pause_note : ''}</p>
        {/if}
        <div class="row wrap footer">
          <div class="grow">
            {#if target.verify}<code class="command">{target.verify}</code>
            {:else}<div class="dim small">No verification command</div>{/if}
            <CheckSequence labels={target.named_checks?.map(c => c.label)}/>
            {#if target.live_drive}
              <details class="small">
                <summary>Live drive · saved</summary>
                <code class="command">{target.live_drive}</code>
              </details>
            {:else}
              <span class="dim small">No Live drive script</span>
            {/if}
            <button class="link packs" onclick={() => addons(target)}>
              <Blocks size={14}/>{target.packs.length ? target.packs.map(id => packs.find(p => p.id === id)?.name).join(' · ') : 'Manage add-ons'}
            </button>
          </div>
          <div class="actions">
            {#if !target.active && target.kind !== 'local'}
              <button class="link dim" onclick={() => edit = { action:'detach', target }}>Detach</button>
            {/if}
            <Button onclick={() => edit = { action:'edit', target }}>Configure</Button>
            {#if !target.active && forDev(target)}
              <Button onclick={() => edit = { action:'activate', target }}>Use for dev</Button>
            {/if}
          </div>
        </div>
        {@render setup(target)}
      </Card>
    {/each}
    {#if !showing.length && !pool.length}<p class="page-note">No matching environments.</p>{/if}
    {#if pool.length}
      <h2>Shared test boxes</h2>
      <p class="page-note">All projects can borrow the first free match. Tests wait automatically. Your active dev target stays the same.</p>
      {#each pool as machine (machine.id)}
        <Card as="article" pad aria-label={machine.name}>
          <div class="row wrap"><h2>{machine.name}</h2><span class="small dim">{platforms[machine.platform]}</span></div>
          <TestBox {machine} {now} changed={() => refresh('reload')}/>
        </Card>
      {/each}
    {:else if inventory && !query && !connection}
      <h2>Shared test boxes</h2>
      <p class="page-note">No shared boxes are visible. A disposable VM joins when the server sees its Tailscale <code>tag:sf-test</code> tag.
        {@render boxHelp()}</p>
    {/if}
  {:else if selected}
    <Card pad class="target">
      <div class="machine">
        {@render identity(selected, selected.active)}
        {@render availability(selected, undefined)}
        {@render probe(selected)}
      </div>
      <div class="row wrap small dim">
        <div class="grow">
          {ws.project!.name} · Shared test results expire in 5 minutes.
        </div>
        {@render setup(selected)}
      </div>
    </Card>
    {#if selected.paused}<p class="warn page-note">New work paused for maintenance{selected.pause_note ? ' · ' + selected.pause_note : ''}</p>{/if}
    <div class="catalog">
      {#each catalog as pack (pack.id)}
        {const other = $derived(targets.find(t => pack.platforms.includes(t.platform)))}
        <PackCard target={selected} {pack} {packs} {now} {busy}
          attempt={testing?.id === selected.id && testing.pack === pack.id ? testing : undefined}
          configure={change => edit = { action: 'pack', target: selected!, pack, change }}
          test={() => testSetup(selected!, pack.id)} check={() => refresh('one', selected!.id)}>
          {#if other}
            <Button onclick={() => addons(other)}>View {platforms[other.platform]}</Button>
          {:else if owner}
            <Button disabled={busy}
              onclick={() => add(pack.platforms[0] === 'unknown' ? undefined : pack.platforms[0])}>Add environment</Button>
          {/if}
        </PackCard>
      {:else}<p class="page-note">No matching add-ons.</p>{/each}
    </div>
  {:else}
    <p class="page-note">That environment is no longer attached. Choose an environment to see its add-ons.</p>
  {/if}
{/snippet}

{#if globalPool}
  <div class="pool-tools row wrap">
    <input type="search" aria-label="Search machines" placeholder="Find machine or project…" bind:value={query}/>
    <Picker label="Show machines" bind:value={filter} selected={machineFilters[filter]} disabled={!!comparison}>
      {#each Object.entries(machineFilters) as [value, label]}<option {value}>{label}</option>{/each}
    </Picker>
    {@render filters()}
    <Picker label="Filter by system" bind:value={system} selected={system ? platforms[system] : 'All systems'}>
      <option value="">All systems</option>
      {#each systems as platform}<option value={platform}>{platforms[platform]}</option>{/each}
    </Picker>
    <div class="row wrap">{@render actions()}</div>
  </div>
  {@render content()}
{:else}
  <WorkspacePage {title} search={view === 'Server' ? 'Search machines' : 'Search ' + view.toLowerCase()} bind:query {filters} {actions}>
    {#snippet tabs()}<AdminNav/>{/snippet}
    {@render content()}
  </WorkspacePage>
{/if}

{#if edit}
  <EnvironmentEditor {edit} available={unassigned} catalog={packs} {now} {close} {saved}/>
{:else if change}
  <MachineRequestEditor edit={change} {now} close={() => closeRequest()} saved={() => closeRequest(true)}/>
{/if}

<style>
  .pool-tools { gap: 8px; margin-bottom: var(--section-gap) }
  .pool-tools input { flex: 1 1 210px; max-width: 100%; width: auto }
  .pool-tools > :global(.picker) { flex: 1 1 160px }
  .pool-tools > div { gap: 8px }
  .approval { margin-bottom: 14px }
  .machine { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1.15fr) auto; align-items: center; gap: 18px }
  .identity { gap: 14px }
  .device { display: grid; place-items: center; width: 40px; height: 40px; flex: none; background: var(--selection); border-radius: 10px; color: var(--accent) }
  .chip { padding: 3px 8px; border-radius: 6px; font-size: 11px; font-weight: 550; color: var(--accent); background: var(--selection) }
  .reading { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 12px }
  .reading span[role=status] { flex-basis: 100% }
  :global(.record.requests) { margin-bottom: var(--section-gap); padding-block: 14px; border-color: var(--blue-edge) }
  .request { border-top: 1px solid var(--line); padding-top: 12px; font-size: 13px }
  .request p { margin-top: 4px }
  .request > .grow { flex-basis: 330px }
  .actions > .grow { flex-basis: 210px }
  .health { font-size: 13px }
  .checked { justify-content: flex-end; gap: 12px }
  .footer { padding-top: 12px; border-top: 1px solid var(--line); gap: 12px }
  code { font-size: 12px; color: var(--soft); white-space: pre-wrap }
  code.command { display: block; max-height: 7em; overflow-y: auto }
  .packs { margin-top: 7px; display: flex; white-space: normal; text-align: left }
  details { color: var(--dim) }
  details p { margin-block: 8px }
  summary { cursor: pointer; color: var(--soft) }
  .alert { margin-bottom: var(--section-gap) }
  .page-note > .grow { flex-basis: 340px }
  .catalog { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(345px,100%),1fr)); gap: var(--section-gap) }
  :global(.record.target) { margin-bottom: var(--section-gap) }
  :global(.record.target) .grow { flex-basis: 240px }
  :global(.record.target) details[open] { flex-basis: 100% }
  @media (max-width: 860px) {
    .machine { grid-template-columns: minmax(0,1fr) auto; gap: 12px }
    .health { grid-column: 1 / -1; grid-row: 2 }
    .checked time { display: none }
    .footer > .grow { flex-basis: 100% }
  }
  @media (max-width: 395px) {
    .page-note { font-size: 12px }
    .device { display: none }
    :global(.add-environment) { font-size: 11px; padding-inline: 5px }
    :global(.add-environment svg) { display:none }
  }
</style>
