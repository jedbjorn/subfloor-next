<script lang="ts">
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import type { GitHubSettings } from './github'
  import GitHubCI from './GitHubCI.svelte'
  import HelpLink from './HelpLink.svelte'

  let settings = $state.raw<GitHubSettings>()
  let repository = $state('')
  let valid = $derived(/^(?!.*--.*\/)[a-z0-9](?:[a-z0-9-]{0,37}[a-z0-9])?\/(?!\.{1,2}$)[a-z0-9._-]{1,100}$/i.test(repository))
  let disconnecting = $state<number>()
  let busy = $state(false)
  let error = $state('')
  let notice = $state('')
  const path = '/projects/' + ws.project!.id + '/github'

  $effect(() => {
    ws.receivedAt
    if (busy) return
    const controller = new AbortController()
    api<GitHubSettings>(path, undefined, controller.signal).then(result => {
      if (!controller.signal.aborted && result.revision >= (settings?.revision ?? 0)) {
        if (settings?.revision !== result.revision) notice = ''
        settings = result
      }
    }).catch(e => {
      if (!controller.signal.aborted) {
        settings = undefined
        error = message(e)
      }
    })
    return () => controller.abort()
  })

  async function bind(repo: string) {
    if (!settings?.can_bind || busy) return
    busy = true
    error = notice = ''
    try {
      settings = await api<GitHubSettings>(path, {
        revision: settings.revision, repository: repo, ci: 'off', required: [],
      })
      repository = ''
      disconnecting = undefined
      notice = repo ? 'Repository connected. CI is off.' : 'Repository disconnected.'
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="panels">
  <section class="surface record" aria-label="GitHub repository">
    <div class="row wrap">
      <h2 class="row grow"><GitPullRequest size={18} class="accent"/> GitHub pull requests</h2>
      <HelpLink page="delivery" section="check-a-github-pull-request"/>
    </div>
    {#if settings}
      <p class="dim">{ws.project!.name} · {settings.repository ? 'Configured' : 'Off'}</p>
      {#if settings.repository}
        <code>https://github.com/{settings.repository}</code>
      {:else if settings.can_bind}
        <label class="field">GitHub.com repository
          <input bind:value={repository} placeholder="owner/repository"
            autocomplete="off" spellcheck="false" disabled={busy}/>
        </label>
        {#if valid}
          <code>https://github.com/{repository}</code>
        {:else if repository}
          <p class="warn">Use owner/repository.</p>
        {/if}
      {/if}
      {#if settings.can_bind && disconnecting !== settings.revision}
        <p>All members can check private PRs via the server owner’s account.</p>
      {/if}
      {#if !settings.can_bind}
        <p>Only the server owner can {settings.repository ? 'disconnect' : 'connect'} locally.{settings.repository
          ? ' Members can check private PRs via that account.' : ''}</p>
      {:else if !settings.repository}
        <div class="actions">
          <button class="btn primary" disabled={!valid || busy || ws.stale} onclick={() => bind(repository)}>Connect repository</button>
        </div>
      {:else if disconnecting === settings.revision}
        <p class="warn">Disconnecting deletes all saved PR snapshots and turns off CI and Maintenance.</p>
        <div class="actions">
          <button class="btn" disabled={busy} onclick={() => disconnecting = undefined}>Cancel</button>
          <button class="btn danger" disabled={busy || ws.stale} onclick={() => bind('')}>Confirm disconnect</button>
        </div>
      {:else}
        <div class="actions">
          {#if ws.data?.can_maintain}
            <button class="link" onclick={() => ws.navigate({ tab: 'Admin', admin: 'Maintenance' })}>Open Maintenance</button>
          {/if}
          <button class="btn danger" disabled={busy} onclick={() => disconnecting = settings!.revision}>Disconnect repository</button>
        </div>
      {/if}
    {:else if !error}
      <p role="status">Reading project settings…</p>
    {/if}
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if notice}<p class="accent" role="status">{notice}</p>{/if}
  </section>
  {#if settings}
    <section class="surface record">
      {#if settings.repository && settings.can_edit}
        {#key settings.revision}
          <GitHubCI {settings} saved={next => { settings = next; notice = 'Project CI saved.' }}/>
        {/key}
      {:else}
        <h3>Project CI · Off</h3>
      {/if}
    </section>
  {/if}
</div>

<style>
  .panels { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); align-items: start; gap: var(--section-gap) }
  section { font-size: 13px; color: var(--soft) }
  .record + .record { margin-top: 0 }
  .link { margin-right: auto; min-height: 32px }
  h2, h3 { color: var(--ink) }
  code { color: var(--accent); user-select: all }
  @media (max-width: 800px) { .panels { grid-template-columns: minmax(0, 1fr) } }
</style>
