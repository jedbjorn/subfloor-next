<script lang="ts">
  import { Button, Field, GitIcon, Picker, Segmented, Status } from './lib/ui'
  import { ADOPTED, reasons } from './gitWork'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import { untrack } from 'svelte'
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import FolderPlus from '@lucide/svelte/icons/folder-plus'
  import Users from '@lucide/svelte/icons/users'
  import UserRound from '@lucide/svelte/icons/user-round'
  import Building2 from '@lucide/svelte/icons/building-2'
  import { api, message, type CommandMode, type Mode, type Project } from './api'
  import AllowedCommands from './AllowedCommands.svelte'
  import SourceLine from './SourceLine.svelte'
  import { commandHints, commandModes } from './commands'
  import { drainNotice, modeNames, modeSeats } from './team'
  import { workspace as ws } from './workspace.svelte'
  import { merged } from './lastSave'
  import MachineFields from './MachineFields.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import { registration, kinds, platforms, type Fleet, type ServerMachine } from './environments'

  let { project, cancel }: { project?: Project; cancel?: () => void } = $props()
  const pathId = $props.id()
  const initial = untrack(() => project)
  let create = $state(false)
  let path = $state(initial?.path ?? '')
  let name = $state(initial?.name ?? '')
  // A saved project's dev target is chosen in Environments: this form follows it.
  let dev = $derived(project?.dev ?? 'Local')
  let target = $derived(project?.machine_id ?? '')
  let fleet = $state.raw<ServerMachine[]>([])
  let machine = $state(registration())
  let registering = $derived(target === 'tailscale')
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
  // Command access: the project's own choice, or the global default. It is
  // stored at once, apart from the fields that wait for Save changes.
  let commands = $derived<CommandMode | null>(project?.commands ?? null)
  let commandsError = $state('')
  let serverCommands = $derived(ws.data?.commands_default ?? 'approve')
  let shownCommands = $derived(commands ?? serverCommands)
  // A new project starts with the global team size.
  let mode = $state<Mode>(initial?.mode ?? untrack(() => ws.data?.server_defaults.team ?? 'solo'))
  const icons = { solo: UserRound, small: Users, large: Building2 }
  // Each choice's seats in words stand under it, so the counts read beside the choice.
  const modes = (['solo', 'small', 'large'] as const).map(value => ({
    value, label: modeNames[value], icon: icons[value], title: modeNames[value] + ' · ' + modeSeats[value],
  }))
  // Running work finishes on the seats a smaller team drains. Nothing is cancelled.
  let drain = $derived(project && mode !== project.mode ? drainNotice(project, mode) : '')
  // The form follows what is saved, except for what the person is changing.
  const fields = ({ name, verify, mode }: Project) => ({ name, verify, mode })
  let opened = initial && fields(initial)
  $effect(() => {
    const live = project && fields(project)
    untrack(() => {
      if (opened && live) ({ name, verify, mode } = merged(opened, { name, verify, mode }, live))
      opened = live
    })
  })
  let busy = $state(false)
  let error = $state('')
  let saved = $state(false)
  let changed = $derived(!project || name !== project.name || verify !== project.verify || mode !== project.mode)
  let readonly = $derived(project && project.role !== 'admin')
  let needsCommand = $derived(!!project?.check_labels?.length && !verify.trim())

  async function chooseCommands(next: CommandMode | null) {
    const saved = project!
    commands = next
    busy = true
    commandsError = ''
    try {
      // The rest as it is saved: what is typed above stays unsaved.
      await api('/projects/' + saved.id, { name: saved.name, verify: saved.verify, mode: saved.mode,
        environment_revision: saved.environment_revision, target_id: saved.machine_id, commands: next })
      await ws.refresh()
    } catch (e) {
      commands = saved.commands ?? null
      commandsError = message(e)
    } finally {
      busy = false
    }
  }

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
        name: name.trim(), verify: verify.trim(), mode, environment_revision: project?.environment_revision,
        ...(project && { commands }),
        ...(registering ? { registration: { ...machine, kind: target } } : { target_id: target || undefined }),
        ...(!project && { path: path.trim() }),
        ...(!project && create && { create: true }),
      })
      if (project) {
        name = result.name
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
    <Segmented label="Project source" fill class="source">
      <button type="button" disabled={busy} aria-pressed={!create} onclick={() => { create = false; error = '' }}>
        <FolderGit2 size={15}/> Existing repo
      </button>
      <button type="button" disabled={busy} aria-pressed={create} onclick={() => { create = true; error = '' }}>
        <FolderPlus size={15}/> New project
      </button>
    </Segmented>
  {/if}
  <Field label={create ? 'New folder path' : 'Project folder'} for={pathId}
    hint={create ? 'Enter a new absolute path on the server. Subfloor initializes Git.' : !project ? 'Absolute path on the server. Builds use committed files.' : undefined}>
    <input id={pathId} data-focus class="mono" placeholder="/home/user/repos/my-project" required
      disabled={!!project} bind:value={path} autocapitalize="off" spellcheck="false"/>
  </Field>
  {#if project}
    <div class="field">
      <span class="mode">GitHub</span>
      {#if project.github.repository}
        <a class="row github" href={'https://github.com/' + project.github.repository} target="_blank" rel="noopener noreferrer">{project.github.repository} <ExternalLink size={13} aria-hidden="true"/></a>
        {#if project.github.adopted}<small>{ADOPTED}</small>{/if}
      {:else}
        <span class="row wrap">
          <GitIcon state="off" decorative/> <span title={project.github.reason ? reasons[project.github.reason] : undefined}>Not connected</span>
          {#if !readonly}<button type="button" class="link" onclick={() => ws.navigate({ settings: 'github' })}>GitHub settings</button>{/if}
        </span>
      {/if}
    </div>
  {/if}
  <Field label="Project name">
    <input placeholder={project ? 'Project name' : path.trim().split('/').filter(Boolean).at(-1) || 'Use folder name'}
      required={!!project} disabled={readonly} bind:value={name}/>
  </Field>
  <div class="field">
    <span class="mode">Project mode</span>
    <Segmented label="Project mode" fill class="team" disabled={readonly} bind:value={mode} options={modes}/>
    <div class="seats" aria-hidden="true">
      {#each modes as m}<small class={['mono', { on: m.value === mode }]}>{modeSeats[m.value]}</small>{/each}
    </div>
    {#if drain}
      <p class="small warn" role="status">{drain}</p>
    {:else}
      <small>{mode === 'solo' ? 'Plan with PLN, build with DEV, review with REV.' : 'Adds more seats and full sprints. Switch any time.'}</small>
    {/if}
  </div>
  {#if project}
    <div class="field">
      <div class="row wrap">
        <span class="mode grow">Commands</span>
        <SourceLine source={commands === null ? ws.data!.server_defaults.sources.commands : 'project'}
          disabled={busy} reset={commands === null || readonly ? undefined : () => chooseCommands(null)}/>
      </div>
      <Segmented label="Commands" fill class="commands" disabled={readonly || busy}
        value={shownCommands} onchange={chooseCommands} options={commandModes}/>
      <small>{commandHints[shownCommands]}</small>
      {#if commandsError}<p class="line" role="alert"><Status state="failed" label={commandsError} written/></p>{/if}
      {#if project}<AllowedCommands project={project.id}/>{/if}
    </div>
    <div class="field">
      <div class="row wrap">
        <h3 class="grow">Dev target · {dev}</h3>
        {#if !readonly}
          <button type="button" class="link" onclick={() => ws.navigate({tab: 'Admin'})}>Manage environments</button>
        {/if}
      </div>
      {#if project.dev_paused}
        <p class="warn small">New builds and sprints are paused for maintenance.</p>
      {/if}
    </div>
  {:else}
    <Field label="Where do we test this project?">
      <Picker label="Where do we test this project?" bind:value={target}>
        <option value="">Local · this server{fleet.some(m => m.kind === 'local' && m.paused) ? ' · paused' : ''}</option>
        {#each fleet.filter(m => m.kind !== 'local' && !m.pooled) as m}
          <option value={m.id}>{m.name} · {kinds[m.kind]} · {platforms[m.platform]}{m.paused ? ' · paused' : ''}</option>
        {/each}
        <option value="tailscale">New Tailscale device</option>
      </Picker>
    </Field>
    {#if registering}
      <MachineFields bind:machine/>
    {/if}
  {/if}
  {#snippet verifyLabel()}Verification command {#if !project?.check_labels?.length}<span class="dim">(optional)</span>{/if}{/snippet}
  <Field label={verifyLabel}>
    <textarea disabled={readonly} aria-label="Verification command" class="mono" bind:value={verify} rows="2" placeholder="npm test" autocapitalize="off" spellcheck="false"></textarea>
    <small>{remote ? 'Runs in a temporary checkout on the dev machine.' : 'Runs in a clean copy on the server. Let it use a free port, not a fixed one.'}</small>
    <CheckSequence labels={project?.check_labels}/>
  </Field>
  {#if needsCommand}<p class="small warn">Remove additional checks in Admin → Environments first.</p>{/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  {#if readonly}
    <p class="dim small">Only a project admin can change these settings.</p>
  {:else}
    <div class="actions">
      {#if saved && !changed}<span class="small row" role="status"><Status state="done" label="Saved" written/></span>{/if}
      {#if cancel}<Button size="lg" type="button" onclick={cancel} disabled={busy}>Cancel</Button>{/if}
      <Button variant="primary" size="lg" type="submit" disabled={busy || !changed || !path.trim() || needsCommand}>
        {busy ? 'Saving…' : project ? 'Save changes' : create ? 'Create project' : 'Add project'}
        {#if !project}<ArrowRight size={16}/>{/if}
      </Button>
    </div>
  {/if}
</form>

<style>
  .fields :global(.source button) { padding: 6px 3px; min-height: 24px }
  .mode { font-size: 13px; font-weight: 500 }
  .fields :global(.team button), .fields :global(.commands button) { flex: 1 1 0; justify-content: center }
  .seats { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 3px; padding: 0 3px; text-align: center }
  .seats small { font-size: 11px; color: var(--faint); line-height: 1.3 }
  .seats small.on { color: var(--dim) }
  textarea { min-height: 3em }
</style>
