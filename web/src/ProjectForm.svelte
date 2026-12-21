<script lang="ts">
  import { untrack } from 'svelte'
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import Check from '@lucide/svelte/icons/check'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import FolderPlus from '@lucide/svelte/icons/folder-plus'
  import Users from '@lucide/svelte/icons/users'
  import UserRound from '@lucide/svelte/icons/user-round'
  import { api, message, type Project } from './api'
  import { workspace as ws } from './workspace.svelte'
  import MachineFields from './MachineFields.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import HelpLink from './HelpLink.svelte'
  import { registration, kinds, platforms, type Fleet, type ServerMachine } from './environments'

  let { project, cancel }: { project?: Project; cancel?: () => void } = $props()
  const pathId = $props.id()
  const initial = untrack(() => project)
  let create = $state(false)
  let path = $state(initial?.path ?? '')
  let name = $state(initial?.name ?? '')
  let dev = $state(initial?.dev ?? 'Local')
  let target = $state(initial?.machine_id ?? '')
  let revision = $state(initial?.environment_revision)
  let fleet = $state.raw<ServerMachine[]>([])
  let machine = $state(registration())
  let registering = $derived(target === 'vm' || target === 'tailscale')
  let remote = $derived(project ? dev !== 'Local' : !!target)
  // Keep the onboarding draft while DevOps enrolls a machine, then
  // refresh the available targets when the operator comes back.
  let choosing = $derived(!initial && ws.data?.is_owner && !ws.route.ops)
  $effect(() => {
    if (!choosing) return
    const controller = new AbortController()
    void api<Fleet>('/machines', undefined, controller.signal).then(result => { fleet = result.machines })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
  let verify = $state(initial?.verify ?? '')
  let mode = $state<Project['mode']>(initial?.mode ?? 'solo')
  let busy = $state(false)
  let error = $state('')
  let saved = $state(false)
  let changed = $derived(!project || name !== project.name || dev !== project.dev ||
    verify !== project.verify || mode !== project.mode)
  let readonly = $derived(project && project.role !== 'admin')
  let needsCommand = $derived(!!project?.check_labels?.length && !verify.trim())

  async function save(event: SubmitEvent) {
    event.preventDefault()
    if (busy || readonly || !changed || needsCommand) return
    if (!project && !path.trim().startsWith('/')) {
      error = 'Enter an absolute path on the Subfloor host.'
      return
    }
    busy = true
    error = ''
    try {
      const result = await api<Project>(project ? '/projects/' + project.id : '/projects', {
        name: name.trim(), verify: verify.trim(), mode, environment_revision: revision,
        ...(registering ? { registration: { ...machine, kind: target } } : { target_id: target || undefined }),
        ...(!project && { path: path.trim() }),
        ...(!project && create && { create: true }),
      })
      if (project) {
        name = result.name
        dev = result.dev
        target = result.machine_id
        revision = result.environment_revision
        verify = result.verify
        await ws.refresh()
        saved = true
      } else {
        cancel?.()
        ws.switchProject(result.id)
      }
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

<form class="fields" onsubmit={save}>
  {#if !project}
    <div class="segments source" role="group" aria-label="Project source">
      <button type="button" disabled={busy} aria-pressed={!create} onclick={() => { create = false; error = '' }}>
        <FolderGit2 size={15}/> Existing repo
      </button>
      <button type="button" disabled={busy} aria-pressed={create} onclick={() => { create = true; error = '' }}>
        <FolderPlus size={15}/> New project
      </button>
    </div>
  {/if}
  <div class="field">
    <label for={pathId}>{create ? 'New folder path' : 'Repository path'}</label>
    <input id={pathId} data-focus class="mono" placeholder="/home/user/repos/my-project" required
      disabled={!!project} bind:value={path} autocapitalize="off" spellcheck="false"/>
    {#if create}
      <small>Enter a new absolute path on the server. Subfloor initializes Git.</small>
    {:else if !project}
      <small>Absolute path on the server. Builds use committed files.
        <HelpLink page="admin" section="transfer-v1-project-knowledge" label="Import from v1"/></small>
    {/if}
  </div>
  <label class="field">
    Project name
    <input placeholder={project ? 'Project name' : path.trim().split('/').filter(Boolean).at(-1) || 'Use folder name'}
      required={!!project} disabled={readonly} bind:value={name}/>
  </label>
  <div class="field">
    <div class="row wrap">
      <span class="grow mode">Project mode</span>
      <div class="segments" role="group" aria-label="Project mode">
        <button type="button" disabled={readonly} aria-pressed={mode === 'solo'} onclick={() => mode = 'solo'}>
          <UserRound size={14}/> Solo
        </button>
        <button type="button" disabled={readonly} aria-pressed={mode === 'team'} onclick={() => mode = 'team'}>
          <Users size={15}/> Team
        </button>
      </div>
    </div>
    <small>{mode === 'solo' ? 'Chat with DEV and ADM.' : 'Adds PLN, REV and sprints.'}
      <HelpLink page="workspace" section="add-a-project"/></small>
  </div>
  {#if project}
    <div class="field">
      <div class="row wrap">
        <h3 class="grow">Dev target · {dev}</h3>
        {#if !readonly}
          <button type="button" class="link" onclick={() => ws.navigate({tab: 'Admin'})}>Manage environments</button>
        {/if}
      </div>
      {#if revision !== project.environment_revision}
        <p class="warn small">The target changed. Reopen Settings to load the latest check.</p>
      {:else if project.dev_paused}
        <p class="warn small">New builds and sprints are paused for maintenance.</p>
      {/if}
    </div>
  {:else}
    <label class="field">
      Where do we test this project?
      <select aria-label="Where do we test this project?" bind:value={target}
        onchange={e => { if (['vm','tailscale'].includes(e.currentTarget.value)) machine.kind = e.currentTarget.value === 'vm' ? 'vm' : 'tailscale' }}>
        <option value="">Local · this server{fleet.some(m => m.kind === 'local' && m.paused) ? ' · paused' : ''}</option>
        {#each fleet.filter(m => m.kind !== 'local') as m}
          <option value={m.id}>{m.name} · {kinds[m.kind]} · {platforms[m.platform]}{m.paused ? ' · paused' : ''}</option>
        {/each}
        <option value="vm">New VM</option>
        <option value="tailscale">New Tailscale device</option>
      </select>
    </label>
    {#if registering}
      <MachineFields bind:machine fixedKind/>
    {/if}
  {/if}
  <label class="field">
    <span>Verification command {#if !project?.check_labels?.length}<span class="dim">(optional)</span>{/if}</span>
    <textarea disabled={readonly} aria-label="Verification command" class="mono" bind:value={verify} rows="2" placeholder="npm test" autocapitalize="off" spellcheck="false"></textarea>
    <small>{remote ? 'Runs in a temporary checkout on the dev machine.' : 'Runs in a clean copy on the server.'}</small>
    <CheckSequence labels={project?.check_labels}/>
  </label>
  {#if needsCommand}<p class="small warn">Remove additional checks in Admin → Environments first.</p>{/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if readonly}
    <p class="dim small">Only a project admin can change these settings.</p>
  {:else}
    <div class="actions">
      {#if saved && !changed}<span class="good small row" role="status"><Check size={15}/> Saved</span>{/if}
      {#if cancel}<button class="btn large" type="button" onclick={cancel} disabled={busy}>Cancel</button>{/if}
      <button class="btn large primary" type="submit" disabled={busy || !changed || !path.trim() || needsCommand}>
        {busy ? 'Saving…' : project ? 'Save changes' : create ? 'Create project' : 'Add project'}
        {#if !project}<ArrowRight size={16}/>{/if}
      </button>
    </div>
  {/if}
</form>

<style>
  .source button { flex: 1; padding: 6px 3px }
  .mode { font-size: 13px; font-weight: 500 }
  textarea { min-height: 3em }
</style>
