<script lang="ts">
  import { api, ApiError, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card, Field } from './lib/ui'
  import Dialog from './Dialog.svelte'
  import SourceLine from './SourceLine.svelte'
  import MaintenanceDialog from './MaintenanceDialog.svelte'
  import { describeLead } from './models.svelte'
  import { modes, type Mode, type Dashboard, type Action } from './maintenance'
  import { source, affected, issue, impact, type Entry, type Choice, type Roster } from './maintenanceDefaults'
  import { matches } from './search'

  // Project GitHub settings and Global settings share one reviewed edit.
  let { project }: { project?: string } = $props()
  const endpoint = '/maintenance/defaults'
  let data = $state.raw<Roster>()
  let preview = $state.raw<{ data: Roster; item?: Entry }>()
  let lead = $state.raw<Dashboard>()
  let leadRevision = $state('')
  let pick = $state<Choice>('inherit')
  let query = $state('')
  let reading = $state(false)
  let saving = $state(false)
  let notice = $state('')
  let error = $state('')
  let refresh = $state(0)
  let selected = $derived(data?.projects.find(p => p.id === project))
  let targets = $derived(preview ? preview.item ? [preview.item] : affected(preview.data) : [])
  let effective = $derived(pick === 'inherit' ? preview?.item ? preview.data.mode ?? 'off' : 'off' : pick)
  let stale = $derived(!!preview && preview.data.revision !== data?.revision)
  let missing = $derived(targets.some(p => p.mode !== effective && !!issue(p, effective, preview!.data.lead)))
  let disabled = $derived(saving || ws.stale || !data)
  let mode = $derived(data?.mode ?? 'off')
  const description: Record<Mode, string> = {
    off: 'No syncing. Maintenance hides saved items.',
    track: 'Sync alerts and pull requests on demand. No model calls.',
    prepare: 'Allow reviewed fixes when requested. A fix uses model turns and the project’s dev check.',
    drive: 'Allow reviewed fixes with the project’s Live drive scenario. A fix uses model turns.',
  }
  $effect(() => {
    ws.receivedAt
    refresh
    if (saving) return
    const controller = new AbortController()
    reading = true
    api<Roster>(endpoint, undefined, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])).then(next => {
      if (!controller.signal.aborted) data = next
    }).catch(e => {
      if (!controller.signal.aborted) {
        data = undefined
        error = 'Couldn’t read Dependabot settings. ' + message(e)
      }
    }).finally(() => { if (!controller.signal.aborted) reading = false })
    return () => controller.abort()
  })
  function review(item?: Entry, reset = false) {
    if (disabled || !data) return
    error = notice = ''
    pick = reset ? 'inherit' : item?.mode ?? mode
    preview = { data, item }
  }
  async function save() {
    if (disabled || stale || missing || !preview) return
    const { data: before, item } = preview
    const count = targets.length
    saving = true
    error = notice = ''
    try {
      data = await api<Roster>(endpoint, { scope: item ? 'project' : 'global', project: item?.id,
        revision: before.revision, mode: pick }, AbortSignal.timeout(15000))
      notice = (item ? item.name : count + (count === 1 ? ' project' : ' projects')) + ' · ' + modes[effective] + ' saved.'
    } catch (e) {
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t confirm the change. Review the current Dependabot modes before trying again.'
    } finally { preview = undefined; saving = false }
  }
  async function changeLead(action?: Action) {
    if (disabled) return
    saving = true
    error = notice = ''
    try {
      if (!action) {
        leadRevision = data!.revision
        lead = await api<Dashboard>('/maintenance')
      } else if (lead && 'lead' in action) {
        await api('/maintenance', { revision: lead.revision, ...action })
        notice = 'Your maintenance lead was saved.'
        lead = undefined
      }
    } catch (e) { error = 'Maintenance lead · ' + message(e); lead = undefined }
    finally { saving = false }
  }
  function go(id: string, page: 'github' | 'checks' | 'maintenance') {
    ws.navigate({ project: id, conversation: undefined, draft: undefined, context: undefined, stream: undefined,
      ...(page === 'github' ? { tab: 'Settings', settings: 'github' } :
        { tab: 'Admin', admin: page === 'checks' ? 'Environments' : 'Maintenance' }) })
  }
</script>

{#snippet projectLine(p: Entry)}
  {const reason = $derived(issue(p, p.mode, data?.lead ?? null))}
  <article class="entry" aria-label={p.name}>
    <div>
      {#if !project}<h3>{p.name}</h3><p class="dim">{p.repository || 'No repository connected'}</p>{/if}
      <div class="row wrap links">
        {#if !project}<button class="link" onclick={() => go(p.id, 'github')}>GitHub settings</button>{/if}
        <button class="link" onclick={() => go(p.id, 'checks')}>Dev checks</button>
        {#if p.repository && !project}<button class="link" onclick={() => go(p.id, 'maintenance')}>Maintenance</button>{/if}
      </div>
    </div>
    <div>
      <div class="row wrap">
        <strong>{modes[p.mode]}</strong>
        <SourceLine source={source(p, data!)}/>
      </div>
      {#if p.managed}<p class="dim">Another admin manages this project. Review it in Maintenance to take over.</p>
      {:else if p.fresh && p.repository && data?.mode}<p class="dim">New connection. Your default has yet to be applied.</p>{/if}
      {#if p.events || p.alerts}<p>{[p.events && 'GitHub events on', p.alerts && 'ntfy alerts on'].filter(Boolean).join(' · ')}</p>{/if}
      {#if reason}<p class="warn">{reason}</p>{/if}
      {#if p.paused && (p.mode === 'drive' || p.mode === 'prepare')}<p class="warn">{p.dev} paused. {ws.data!.is_owner ? 'Resume it in VM pool before starting a fix.' : 'The server owner can resume it in VM pool.'}</p>{/if}
    </div>
    {#if p.repository && !p.managed}
      <div class="row wrap ways">
        <Button size="sm" {disabled} onclick={() => review(p)}>{p.pinned ? 'Edit override' : 'Override'}</Button>
        {#if p.pinned || p.fresh}
          <button class="link" disabled={disabled} onclick={() => review(p, true)}>Use {data?.mode ? 'global default' : 'suggested'}</button>
        {/if}
      </div>
    {/if}
  </article>
{/snippet}

<section class={['dependabot', { single: project }]} aria-label="Dependabot">
  {#if error}
    <div class="row wrap alert" role="alert">{error}
      <Button disabled={reading || saving} onclick={() => { error = ''; refresh++ }}>Reload settings</Button>
    </div>
  {/if}
  {#if notice}<p class="small good" role="status">{notice}</p>{/if}
  {#if !data}
    {#if !error}<p class="dim" role="status">Reading Dependabot settings…</p>{/if}
  {:else if project}
    {#if selected}
      <Card as="section" pad>
        <div class="row wrap">
          <h2 class="grow">Dependabot</h2>
          <button class="link" onclick={() => ws.navigate({ global: 'dependabot' })}>Global settings</button>
        </div>
        {@render projectLine(selected)}
      </Card>
    {/if}
  {:else}
    <header>
      <h2>Dependabot</h2>
      <p class="dim">Across the projects you administer. Each project can override your default. Connecting a repository leaves it off until you include it.</p>
    </header>
    {#if !data.projects.length}
      <Card as="section" pad>
        <h3>No projects to configure</h3>
        <p>Start with a project and connect its repository in Settings → GitHub.</p>
        <Button onclick={() => ws.navigate({ global: undefined })}>Add your first project</Button>
      </Card>
    {:else}
      <div class="top">
        <Card as="section" pad aria-label="Dependabot default">
          <h3>Default mode</h3>
          <div class="row wrap">
            <strong>{modes[mode]}</strong>
            <SourceLine source={data.mode ? 'global' : 'suggested'} {disabled}
              reset={data.mode ? () => review(undefined, true) : undefined}/>
          </div>
          <p class="dim grow">{description[mode]}</p>
          <div class="row wrap">
            <Button {disabled} onclick={() => review()}>Set default</Button>
            <span class="dim small">{affected(data).length} of {data.projects.length} projects in scope</span>
          </div>
        </Card>
        <Card as="section" pad aria-label="Maintenance lead">
          <h3>Your maintenance lead</h3>
          <strong>{data.lead ? describeLead(data.lead) : 'No lead selected'}</strong>
          <p class="dim grow">Uses your account when you request fixes. Tracking alone needs no lead.</p>
          <div><Button {disabled} onclick={() => changeLead()}>{data.lead ? 'Change lead' : 'Set lead'}</Button></div>
        </Card>
      </div>
      <div class="row wrap">
        <h2 class="grow heading">Projects · {data.projects.length}</h2>
        <input type="search" placeholder="Find project or repository…" aria-label="Find project or repository" bind:value={query}/>
      </div>
      <Card class="project-list">
        {#each data.projects.filter(p => matches(query, p.name, p.repository, modes[p.mode])) as p (p.id)}
          {@render projectLine(p)}
        {:else}
          <p class="page-note">No matching projects.</p>
        {/each}
      </Card>
    {/if}
  {/if}
</section>

{#if preview}
  <Dialog title={preview.item ? 'Project mode' : 'Dependabot default'} close={() => { if (!saving) preview = undefined }}>
    <div class="fields">
      <Field label={preview.item ? preview.item.name : 'Default for your projects'}>
        <select data-focus bind:value={pick} disabled={saving || stale}>
          <option value="inherit">Use {preview.item && preview.data.mode ? 'global default · ' + modes[preview.data.mode] : 'suggested · Off'}</option>
          {#each Object.entries(modes) as [key, label]}<option value={key}>{label}</option>{/each}
        </select>
      </Field>
      {#if preview.item}
        <p>{pick === 'inherit' ? 'This project will follow future changes to your default.' :
          'This project will keep this mode when your default changes.'}</p>
      {:else}
        <p>The listed changes apply even to projects hidden by your search.</p>
      {/if}
      <p>{description[effective]}</p>
      <p class="small dim">Saving starts no work and grants no event or merge permission.</p>
      {#if !preview.item}
        <h3>Applies to {targets.length} of {preview.data.projects.length} projects</h3>
      {/if}
      {#each targets as p (p.id)}
        {const reason = $derived(p.mode !== effective && issue(p, effective, preview!.data.lead))}
        <div class="change">
          <h3>{p.name}</h3>
          <span class="dim small">{p.repository} · {p.dev}</span>
          <span>{modes[p.mode]} → {modes[effective]}</span>
          {#if impact(p, effective)}<p class="warn">{impact(p, effective)}</p>{/if}
          {#if reason}<p class="warn">{reason}</p>{/if}
        </div>
      {:else}
        <p>No connected projects follow this default yet. You can apply it from a project row.</p>
      {/each}
      {#if !preview.item && targets.length < preview.data.projects.length}
        <p class="dim small">Unchanged · {preview.data.projects.filter(p => !targets.includes(p)).map(p => p.name).join(', ')}</p>
      {/if}
      {#if missing && !stale}
        <p>Cancel, then choose {preview.data.lead ? 'Dev checks for each affected project' : project ? 'Global settings → Set lead' : 'Set lead'}. Review the mode again after setup.</p>
      {/if}
      {#if stale}<p class="warn" role="alert">Dependabot settings changed. Close this preview and review the current projects.</p>{/if}
    </div>
    {#snippet footer()}
      <div class="actions confirm">
        <Button disabled={saving} onclick={() => preview = undefined}>Cancel</Button>
        <Button variant="primary" disabled={disabled || stale || missing} onclick={save}>{saving ? 'Saving…' : preview?.item ? 'Save project mode' : 'Save default'}</Button>
      </div>
    {/snippet}
  </Dialog>
{:else if lead}
  <MaintenanceDialog choice={{ kind: 'lead' }} dashboard={lead} current={lead} {disabled} changedElsewhere={leadRevision !== data?.revision} close={() => lead = undefined}
    save={action => changeLead(action)}/>
{/if}

<style>
  .dependabot { display: grid; gap: var(--section-gap); font-size: 13px; overflow-wrap: anywhere; min-width: 0 }
  .top { display: grid; grid-template-columns: repeat(2, minmax(0,1fr)); gap: var(--section-gap) }
  .top :global(.record) { display: flex; flex-direction: column; margin: 0 }
  .top :global(.record + .record) { margin-top: 0 }
  h2 + p, h3 + p { margin-top: 5px }
  .entry { display: grid; gap: 12px 24px; grid-template-columns: minmax(0,1fr) minmax(0,1fr) minmax(130px,.55fr); align-items: center }
  :global(.project-list) .entry { padding: 16px var(--panel-padding) }
  .entry + .entry { border-top: 1px solid var(--line) }
  .entry .ways { justify-content: flex-end; gap: 4px 12px }
  .entry p { margin-top: 4px }
  .entry .links { gap: 3px 14px; font-size: 12px; margin-top: 4px }
  .entry .link { white-space: normal; text-align: left; min-height: 28px }
  .heading { white-space: nowrap }
  input { max-width: 100%; width: 280px }
  .change { border-top: 1px solid var(--line); padding-top: 10px; display: grid; gap: 4px; overflow-wrap: anywhere }
  .confirm { padding: 12px 16px; border-top: 1px solid var(--line) }
  .fields { overflow-wrap: anywhere }
  .single .entry { display: flex; flex-wrap: wrap; gap: 10px }
  .single .entry > :nth-child(2) { order: -1 }
  @media (max-width: 780px) {
    input { width: min(100%, 220px) }
    .entry, .top { grid-template-columns: minmax(0,1fr) }
    .entry .ways { justify-content: flex-start }
    .entry .link { min-height: 36px }
  }
</style>
