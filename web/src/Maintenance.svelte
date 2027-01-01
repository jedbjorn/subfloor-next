<script lang="ts">
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Settings2 from '@lucide/svelte/icons/settings-2'
  import AdminNav from './AdminNav.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { devSetup } from './devSetup.svelte'
  import MaintenanceDialog from './MaintenanceDialog.svelte'
  import MaintenanceProject from './MaintenanceProject.svelte'
  import { api, ApiError, message } from './api'
  import { behind, describeLead } from './models.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { matches } from './search'
  import { active, complete, integrationReady, revisions, type Action, type AlertSetting, type Dashboard, type Edit, type EventSetting, type Project } from './maintenance'
  import { Button, Empty, Picker, Status } from './lib/ui'

  let data = $state.raw<Dashboard>()
  let edit = $state.raw<{ dashboard: Dashboard; choice: Edit }>()
  let posting = $state('')
  let reading = $state(false)
  let reload = $state(0)
  let error = $state('')
  let conflict = $state('')
  let noPickup = $state.raw<{ id: string; revision: number }>()
  let query = $state('')
  let filter = $state('')
  let disabled = $derived(!!posting || !!conflict || ws.stale)
  let enabled = $derived(data?.projects.filter(p => p.mode !== 'off') ?? [])
  let open = $derived(enabled.flatMap(p => p.items.filter(i => i.state !== 'closed')))
  let ready = $derived(ws.stale ? 0 : enabled.flatMap(p => p.items.filter(i => integrationReady(p, i))).length)
  let inFlight = $derived(open.filter(active).length)
  let uncertain = $derived(enabled.filter(p => !complete(p)).length)
  let projects = $derived((data?.projects ?? []).filter(p =>
    (!filter || (filter === 'enabled' ? p.mode !== 'off' : filter === 'off' ? p.mode === 'off'
      : filter === 'sync' ? p.mode !== 'off' && !complete(p)
      : filter === 'events' ? p.events && p.events.action !== 'off'
      : filter === 'integration' ? !ws.stale && p.items.some(i => integrationReady(p, i))
      : p.items.some(i => filter === 'active' ? active(i) : i.state === filter))) &&
    matches(query, p.name, p.repository, ...p.items.map(i =>
      ['#' + i.number, i.package, i.manifest, i.advisory, i.bot_pr?.package, i.work_ref?.title].join(' ')))
  ).sort((a, b) => Number(b.id === ws.project?.id) - Number(a.id === ws.project?.id) ||
    Number(a.mode === 'off') - Number(b.mode === 'off')))

  // Workspace events and the refresh button only read local records. Never
  // repeat a POST on reconnect, even when its response was lost.
  $effect(() => {
    ws.anywhere()
    reload
    if (posting) return
    const controller = new AbortController()
    reading = true
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])
    api<Dashboard>('/maintenance', undefined, signal).then(result => {
      if (controller.signal.aborted) return
      data = result
      const paused = devSetup.paused?.maintenance
      const project = paused && result.projects.find(p => p.id === paused.project)
      if (project) show({ kind: 'mode', project })
      if (conflict) error = conflict
    }).catch(e => {
      if (controller.signal.aborted) return
      edit = data = undefined
      error = message(e)
    }).finally(() => {
      if (controller.signal.aborted) return
      reading = false
      conflict = ''
    })
    return () => controller.abort()
  })

  function show(choice: Edit) {
    if (!data || disabled) return
    error = ''
    edit = { dashboard: data, choice }
  }

  async function submit(dashboard: Dashboard, action: Action | AlertSetting | EventSetting, project?: Project) {
    if (disabled) return
    posting = project?.id ?? 'lead'
    error = ''
    noPickup = undefined
    edit = undefined
    const setting = 'enabled' in action ? '/notify' : 'action' in action ? '/events' : ''
    try {
      const path = project ? '/projects/' + project.id + '/maintenance' : '/maintenance'
      const body = setting ? action
        : project ? { ...revisions(dashboard, project), request_id: crypto.randomUUID(), ...action }
        : { revision: dashboard.revision, roster_revision: dashboard.roster_revision, ...action }
      data = await api<Dashboard>(path + setting, body, AbortSignal.timeout(setting ? 15000 : 60000))
      if (project && 'operation' in action && action.operation === 'pickup') {
        const updated = data.projects.find(p => p.id === project.id)
        const prior = new Set(project.items.map(i => i.run_id))
        if (updated && !updated.items.some(i => i.run_id && !prior.has(i.run_id))) {
          noPickup = { id: updated.id, revision: updated.revision }
        }
      }
    } catch (e) {
      const stale = e instanceof ApiError && e.status === 409
      let problem: string
      if ('action' in action) {
        if (stale) {
          problem = action.action === 'off'
            ? 'GitHub event settings changed. Review the latest settings before trying again.'
            : 'Couldn’t turn on GitHub events. Check the latest settings, numeric repository ID and GitHub read access.'
        } else if (e instanceof ApiError && e.status === 400) {
          problem = 'Check the GitHub App profile and project settings before trying again.'
        } else problem = 'Couldn’t confirm the change to GitHub events. Reload and check the setting before trying again.'
      } else if ('enabled' in action) {
        problem = stale
          ? 'Alert settings changed. Review the latest settings before trying again.'
          : 'Couldn’t confirm the change to ntfy alerts. Reload and check the setting before trying again.'
      } else problem = (project ? project.name + ' · ' : '') + (e instanceof ApiError && e.status < 500
        ? message(e) : 'Couldn’t confirm the request. Check the latest records before trying again.')
      // Keep stale controls disabled until the records we ask the owner to review arrive.
      if (stale) conflict = problem
      else error = problem
    } finally { posting = '' }
  }
</script>

<WorkspacePage title="Maintenance" search="Search project, repo or package" bind:query>
  {#snippet filters()}
    <Picker label="Filter projects" bind:value={filter}>
      <option value="">All projects</option>
      <option value="enabled">Enabled</option>
      <option value="events">GitHub events</option>
      <option value="sync">Needs sync</option>
      <option value="active">In progress</option>
      <option value="blocked">Needs attention</option>
      <option value="integration">Ready for integration</option>
      <option value="off">Off</option>
    </Picker>
  {/snippet}
  {#snippet actions()}
    <Button title="Reload local records" disabled={reading || !!posting}
      onclick={() => { error = ''; reload++ }}>
      <RefreshCw size={15} class={reading ? 'spin' : ''}/> Reload
    </Button>
  {/snippet}
  {#snippet tabs()}<AdminNav/>{/snippet}
  {#if error}
    <p class="alert" role="alert" {@attach el => el.scrollIntoView({block:'nearest'})}>{error}</p>
  {/if}
  {#if ws.stale}<p class="page-note warn" role="status">{ws.syncMessage}</p>{/if}
  {#if data}
    <div class="summary row wrap">
      <div class="grow">
        <h2>Dependabot · {enabled.length} of {data.projects.length} projects enabled</h2>
        <p>Sync reads GitHub without model calls.</p>
        <button class="link" onclick={() => ws.navigate({ global: 'dependabot' })}>Dependabot defaults and project overrides</button>
      </div>
      <div class="lead row">
        <div class="grow">
          <h3>Your DEV lead</h3>
          <p>{data.lead ? describeLead(data.lead) : 'No model selected'}{#if data.lead?.fallback} · Then {behind(data.lead.fallback).join(' → ')}{/if}</p>
        </div>
        <Button disabled={disabled} onclick={() => show({ kind: 'lead' })}>
          <Settings2 size={15}/> {data.lead ? 'Change lead' : 'Set lead'}
        </Button>
      </div>
    </div>
    {#if enabled.length}
      <div class="counts row wrap" aria-label="Totals">
        <span><strong>{open.length}</strong> known open</span>
        <span title="Queued or running"><strong>{inFlight}</strong> active</span>
        <span><strong>{ready}</strong> ready for integration</span>
        {#if uncertain}<Status state="warning" label={uncertain + (uncertain === 1 ? ' project needs' : ' projects need') + ' sync'} size="dense" written/>{/if}
      </div>
    {/if}
    {#each projects as project (project.id)}
      <MaintenanceProject {project} {show} {disabled} lead={data.lead} owner={data.owner} busy={posting === project.id}
        noPickup={noPickup?.id === project.id && noPickup.revision === project.revision}
        configure={setting => submit(data!, setting, project)}
        sync={() => submit(data!, { operation: 'sync' }, project)}/>
    {:else}
      <Empty>No projects match these filters.</Empty>
    {/each}
  {:else if !error}
    <p role="status" class="dim">Reading maintenance records…</p>
  {/if}
</WorkspacePage>

{#if edit && data}
  <MaintenanceDialog {...edit} current={data} {disabled} close={() => edit = undefined}
    save={action => submit(edit!.dashboard, action, 'project' in edit!.choice ? edit!.choice.project : undefined)}/>
{/if}

<style>
  .alert, .summary, .counts { margin-bottom: var(--section-gap) }
  .summary { gap: 14px 28px }
  .summary > .grow { flex-basis: 340px }
  .summary p { font-size: 13px; margin-top: 4px; color: var(--dim) }
  .lead { gap: 16px; max-width: 100%; flex: 0 1 415px }
  .counts { gap: 8px 22px; font-size: 13px; color: var(--soft) }
  .counts strong { font-family: var(--mono) }
  @media (max-width: 600px) {
    .counts { font-size: 12px; column-gap: 12px }
  }
</style>
