<script lang="ts">
  import DependabotSettings from './DependabotSettings.svelte'
  import GitPullRequest from '@lucide/svelte/icons/git-pull-request'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import type { GitHubSettings } from './github'
  import GitHubCI from './GitHubCI.svelte'
  import NeverPost from './NeverPost.svelte'
  import { Button, Card, Checkbox, Field, GitIcon } from './lib/ui'
  import { ADOPTED, reasons } from './gitWork'
  import { mergeSettings } from './mergeSettings.svelte'
  import MergeQuestion from './MergeQuestion.svelte'
  import { attention } from './attention.svelte'
  import { githubNotice } from './attention'
  import { clock } from './prWatch'
  import SourceLine from './SourceLine.svelte'

  let settings = $state.raw<GitHubSettings>()
  let link = $derived(ws.project!.github)
  // What the project folder names stands there already, until the person types.
  let typed = $state<string>()
  let repository = $derived(typed ?? link.found)
  let valid = $derived(/^(?!.*--.*\/)[a-z0-9](?:[a-z0-9-]{0,37}[a-z0-9])?\/(?!\.{1,2}$)[a-z0-9._-]{1,100}$/i.test(repository))
  let disconnecting = $state<number>()
  let busy = $state(false)
  let error = $state('')
  let notice = $state('')
  const path = '/projects/' + ws.project!.id + '/github'
  // Pull requests the server watches that GitHub won't answer for.
  let unread = $derived(githubNotice(attention.items, ws.project!.id, clock))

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

  // The one switch for work REV has not approved yet.
  $effect(() => {
    settings?.revision
    mergeSettings.load(ws.project!.id, true)
  })
  async function set(key: 'draft_prs' | 'merge_deploys', on: boolean | null) {
    busy = true
    error = notice = ''
    try { await mergeSettings.save(ws.project!.id, { [key]: on }) }
    catch (e) {
      error = message(e)
      if (on !== null) mergeSettings[key] = !on
    }
    finally { busy = false }
  }

  async function bind(repo: string) {
    if (!settings?.can_bind || busy) return
    busy = true
    error = notice = ''
    try {
      settings = await api<GitHubSettings>(path, {
        revision: settings.revision, repository: repo, ci: 'off', required: [],
      })
      typed = undefined
      disconnecting = undefined
      notice = repo ? 'Repository connected. CI is off.' : 'Repository disconnected.'
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="panels">
  <Card as="section" pad aria-label="GitHub repository">
    <div class="row wrap">
      <h2 class="row grow"><GitPullRequest size={18} class="accent"/> GitHub pull requests</h2>
    </div>
    {#if settings}
      <p class="dim">{ws.project!.name} · {settings.repository ? 'Configured' : 'Off'}</p>
      {#if unread}<p class="warn" role="status">{unread}</p>{/if}
      {#if settings.repository}
        <code>https://github.com/{settings.repository}</code>
        {#if link.adopted}<p class="dim small">{ADOPTED}</p>{/if}
        {#if mergeSettings.github}
          <div class="row wrap">
            <Checkbox class="grow" bind:checked={mergeSettings.draft_prs} disabled={busy || ws.stale || !mergeSettings.can_edit}
              onchange={e => set('draft_prs', e.currentTarget.checked)}>Open a draft PR before review</Checkbox>
            <SourceLine source={mergeSettings.draft_prs_source} disabled={busy || ws.stale}
              reset={mergeSettings.draft_prs_source === 'project' && mergeSettings.can_edit
                ? () => set('draft_prs', null) : undefined}/>
          </div>
          <p class="dim small">CI starts right away. The PR says “Not reviewed” until REV approves.</p>
          {#if mergeSettings.merge_deploys === null}
          <MergeQuestion/>
          <p class="dim small">Until an admin answers, a sprint merges its verified PR once its checks pass.</p>
          {:else}
          <Checkbox bind:checked={mergeSettings.merge_deploys} disabled={busy || ws.stale || !mergeSettings.can_edit}
            onchange={e => set('merge_deploys', e.currentTarget.checked)}>Merging deploys to a server</Checkbox>
          <p class="dim small">Publishing a release or package does not count. {mergeSettings.merge_deploys ? 'A sprint leaves its finished PR for you to merge.' : 'A sprint merges its verified PR once its checks pass.'}</p>
          {/if}
        {/if}
      {:else}
        {#if link.reason && link.reason !== 'disconnected'}<p class="row"><GitIcon state="off" decorative/> <span>{reasons[link.reason]}</span></p>{/if}
        {#if settings.can_bind}
        <Field label="GitHub.com repository">
          <input bind:value={() => repository, value => typed = value} placeholder="owner/repository"
            autocomplete="off" spellcheck="false" disabled={busy}/>
        </Field>
        {#if valid}
          <code>https://github.com/{repository}</code>
        {:else if repository}
          <p class="warn">Use owner/repository.</p>
        {/if}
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
          <Button variant="primary" disabled={!valid || busy || ws.stale} onclick={() => bind(repository)}>Connect repository</Button>
        </div>
      {:else if disconnecting === settings.revision}
        <p class="warn">Disconnecting deletes all saved PR snapshots and turns off CI and Maintenance.</p>
        <div class="actions">
          <Button disabled={busy} onclick={() => disconnecting = undefined}>Cancel</Button>
          <Button variant="danger" disabled={busy || ws.stale} onclick={() => bind('')}>Confirm disconnect</Button>
        </div>
      {:else}
        <div class="actions">
          {#if ws.data?.can_maintain}
            <button class="link" onclick={() => ws.navigate({ tab: 'Admin', admin: 'Maintenance' })}>Open Maintenance</button>
          {/if}
          <Button variant="danger" disabled={busy} onclick={() => disconnecting = settings!.revision}>Disconnect repository</Button>
        </div>
      {/if}
    {:else if !error}
      <p role="status">Reading project settings…</p>
    {/if}
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if notice}<p class="accent" role="status">{notice}</p>{/if}
  </Card>
  {#if settings}
    <Card as="section" pad>
      {#if settings.repository && settings.can_edit}
        {#key settings.revision}
          <GitHubCI {settings} saved={next => { settings = next; notice = 'Project CI saved.' }}/>
        {/key}
      {:else}
        <h3>Project CI · Off</h3>
      {/if}
    </Card>
    {#if settings.repository && settings.can_edit}<Card as="section" pad><NeverPost/></Card>{/if}
    {#key settings.revision}<DependabotSettings project={ws.project!.id}/>{/key}
  {/if}
</div>

<style>
  .panels { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); align-items: start; gap: var(--section-gap) }
  .panels > :global(.record) { font-size: 13px; color: var(--soft) }
  .panels > :global(.record + .record) { margin-top: 0 }
  .link { margin-right: auto; min-height: 32px }
  h2, h3 { color: var(--ink) }
  code { color: var(--accent); user-select: all }
  @media (max-width: 800px) { .panels { grid-template-columns: minmax(0, 1fr) } }
</style>
