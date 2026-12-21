<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import UserPlus from '@lucide/svelte/icons/user-plus'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Users from '@lucide/svelte/icons/users'
  import WorkspacePage from './WorkspacePage.svelte'
  import Dialog from './Dialog.svelte'
  import GuideLink from './GuideLink.svelte'
  import HelpLink from './HelpLink.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { api, message, type Project } from './api'
  import { matches } from './search'

  let { sections }: { sections: Snippet } = $props()
  type Person = { login: string; role: Project['role']; owner: boolean; self: boolean; pending: boolean }
  type Roster = { members: Person[]; host: string | null }
  let roster = $state.raw<Roster>()
  let query = $state('')
  let status = $state('')
  let busy = $state(false)
  let login = $state('')
  let role = $state<Project['role']>('user')
  let editing = $state<Person>()
  let mode = $state<'invite' | 'edit' | 'remove'>()
  let error = $state('')
  let endpoint = $derived('/projects/' + ws.project!.id + '/members')
  let members = $derived(roster?.members.filter(p =>
    (!status || p.pending === (status === 'pending')) && matches(query, p.login, p.role)) ?? [])

  async function refresh() {
    busy = true
    error = ''
    try {
      roster = await api<Roster>(endpoint)
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  onMount(() => { void refresh() })
  function open(person?: Person) {
    editing = person
    login = person?.login ?? ''
    role = person?.role ?? 'user'
    mode = person ? 'edit' : 'invite'
    error = ''
  }
  function close() { if (!busy) { mode = undefined; error = '' } }
  async function submit(event: SubmitEvent) {
    event.preventDefault()
    if (!login.trim() || busy) return
    busy = true
    error = ''
    try {
      await api(endpoint, { login: login.trim(), role: mode === 'remove' ? 'remove' : role })
      mode = undefined
      query = ''
      status = ''
      await refresh()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<WorkspacePage title="Settings" search="Search members" bind:query>
  {#snippet filters()}
    <select aria-label="Member status" bind:value={status}>
      <option value="">All members</option>
      <option value="joined">Joined</option>
      <option value="pending">Invited</option>
    </select>
  {/snippet}
  {#snippet actions()}
    <button class="icon" aria-label="Refresh members" title="Refresh members" disabled={busy} onclick={refresh}>
      <RefreshCw size={15} class={busy ? 'spin' : ''}/>
    </button>
    <button class="btn primary" onclick={() => open()} disabled={busy}><UserPlus size={15}/> Invite member</button>
  {/snippet}
  {@render sections()}
  <h2 class="row"><Users size={18} class="accent"/>{ws.project!.name}</h2>
  <p class="page-note">{ws.project!.shared ? 'Shared project' : 'Personal project'} · Chats and model presets stay private.
    <HelpLink page="workspace" section="share-a-project"/></p>
  {#if error && !mode}<p class="alert" role="alert">{error}</p>{/if}
  {#if roster}
    <div class="surface">
      {#each members as person (person.login)}
        <div class="person row">
          <div class="grow">
            <strong>{person.login}</strong>
            <div class="dim small">{person.owner ? 'Server owner' : person.role === 'admin' ? 'Project admin' : 'User'}{person.self ? ' · You' : ''}</div>
          </div>
          <small class={person.pending ? 'warn' : 'good'}>{person.pending ? 'Invited' : 'Joined'}</small>
          {#if !person.owner && !person.self}
            <button class="btn" aria-label={'Manage ' + person.login} onclick={() => open(person)}>Manage</button>
          {/if}
        </div>
      {:else}
        <p class="empty">No matching members.</p>
      {/each}
    </div>
    <p class="dim small help">
      {#if roster.host}
        Invitees join at <strong>https://{roster.host}/</strong> via Tailscale.
      {:else}
        Enable Tailscale Serve so invitees can join.
        {#if ws.data!.is_owner}<button class="link" onclick={() => ws.navigate({settings:'connections'})}>Open Connections</button>{/if}
      {/if}
    </p>
    <GuideLink/>
  {/if}
</WorkspacePage>

{#if mode}
  {const remove = $derived(editing?.pending ? 'Revoke invitation' : 'Remove member')}
  <Dialog title={mode === 'remove' ? remove : editing ? 'Manage access' : 'Invite member'} {close}>
    <form class="fields" onsubmit={submit}>
      {#if mode === 'remove'}
        <p>{editing?.pending ? 'Revoke the invitation to' : 'Remove access to'} <strong>{ws.project!.name}</strong> for <strong>{login}</strong>?
          {#if !editing?.pending}Their active and queued work here will stop.{/if}</p>
      {:else}
        <label class="field">Tailscale login
          <input data-focus required maxlength="255" bind:value={login} type="email" placeholder="name@example.com" disabled={!!editing}/>
        </label>
        <label class="field">Project role
          <select bind:value={role}>
            <option value="user">User</option>
            <option value="admin">Admin</option>
          </select>
          <small>{role === 'admin' ? 'Manage settings, decisions and members.' : 'Run tasks and propose decisions.'}</small>
        </label>
        {#if !editing}
          <p class="dim small">Invite trusted people to run tools here. They join in Subfloor. No email is sent.
            <HelpLink page="tailscale" section="invite-collaborators"/></p>
        {/if}
      {/if}
      {#if error}<p class="alert" role="alert">{error}</p>{/if}
      <div class="actions">
        {#if editing && mode !== 'remove'}
          <button type="button" class="link bad" disabled={busy} onclick={() => mode = 'remove'}>{remove}</button>
        {/if}
        <button type="button" class="btn" disabled={busy} onclick={close}>Cancel</button>
        <button type="submit" class={['btn', mode === 'remove' ? 'danger' : 'primary']}
          disabled={busy || !login.trim() || (mode === 'edit' && role === editing?.role)}>
          {mode === 'remove' ? remove : editing ? 'Save role' : 'Create invitation'}
        </button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  h2 { margin-bottom: 6px }
  .person { padding: 14px var(--panel-padding); gap: 14px; font-size: 13px }
  .person + .person { border-top: 1px solid var(--line) }
  .help { margin-top: 14px }
  .link { margin-right: auto; color: var(--red) }
</style>
