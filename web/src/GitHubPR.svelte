<script lang="ts">
  import { Button, Field, Status } from './lib/ui'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { acceptsPR, botLabel, modes, sourceLabel, type BotSource, type Handoff, type Receipt } from './github'
  import GitHubResults from './GitHubResults.svelte'
  import GitHubCI from './GitHubCI.svelte'

  let { runId, round, source }: { runId: string; round: number; source?: BotSource } = $props()
  let path = $derived('/runs/' + runId + '/github')
  let data = $state.raw<Handoff>()
  let settings = $derived(data?.settings)
  let receipt = $derived(data?.receipt)
  let number = $state('')
  let replacing = $state(false)
  let editing = $state(false)
  let busy = $state(false)
  let error = $state('')
  let failedRefresh = $state<string>()
  let reload = $state(0)
  let receivedAt = $state(0)
  let outdated = $derived(receipt && (receipt.stale || ws.stale || failedRefresh === receipt.id))
  let pinned = $derived(source && source.tree === data?.tree ? source : undefined)
  let valid = $derived(/^[1-9]\d*$/.test(number) && Number(number) <= 2147483647 && Number(number) !== receipt?.number &&
    data && acceptsPR(source, data, data.settings.repository, Number(number)))

  // Workspace events invalidate local snapshots. Only the explicit POST contacts GitHub.
  $effect(() => {
    const snapshot = ws.receivedAt
    reload
    if (busy) return
    const controller = new AbortController()
    api<Handoff>(path, undefined, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])).then(result => {
      if (controller.signal.aborted) return
      if (result.settings.revision !== settings?.revision || result.receipt?.id !== receipt?.id) {
        editing = replacing = false
        number = ''
      }
      receivedAt = snapshot
      data = result
    }).catch(e => {
      if (!controller.signal.aborted) {
        data = undefined
        error = message(e)
      }
    })
    return () => controller.abort()
  })

  async function check(pr: number) {
    if (busy || !settings?.repository || ws.stale || !data || !acceptsPR(source, data, settings.repository, pr)) return
    busy = true
    error = ''
    try {
      await api<Handoff>(path, {
        number: pr, revision: settings.revision, expected: receipt?.id ?? null,
      }, AbortSignal.timeout(35000))
      failedRefresh = undefined
    } catch (e) {
      failedRefresh = receipt?.id
      error = message(e)
    } finally {
      // Re-read the saved result even after a lost response or competing refresh.
      data = undefined
      busy = false
    }
  }

  const explanation = {
    match: 'PR tree, sole parent and base matched the approved result.',
    changed: 'The PR changed during the check. Refresh it to compare again.',
    base_moved: 'The PR base moved. Verify the integrated result against the new base.',
    wrong_parent: 'The PR head must have exactly one parent, the approved base.',
    wrong_tree: 'PR files differed from the approved tree. Review the changes.',
    draft: 'This PR was a draft. Refresh when it is open for review.',
    closed: 'This PR was closed. Choose an open PR.',
    merged: 'This PR had already merged. Verify the integrated result separately.',
    fork: 'The PR branch must be in the connected repository.',
    unavailable: 'Couldn’t verify this PR. Check the number and repository access, then refresh.',
    unconfirmed: 'This check is in progress or was interrupted. Refresh if it stays unconfirmed.',
  }
</script>

{#snippet proof(r: Receipt | null, tree: string, base: string)}
  <dl>
    {#if r?.head}<dt>PR head</dt><dd><code>{r.head}</code></dd>{/if}
    <dt>Approved tree</dt><dd><code>{tree}</code></dd>
    {#if r?.tree && r.tree !== tree}<dt>PR tree</dt><dd><code class="warn">{r.tree}</code></dd>{/if}
    <dt>Approved base</dt><dd><code>{base}</code></dd>
    {#if r?.base && r.base !== base}<dt>PR base</dt><dd><code class="warn">{r.base}</code></dd>{/if}
  </dl>
{/snippet}

{#if error}
  <p class="alert" role="alert">{error}</p>
  <div><Button size="field" onclick={() => { error = ''; data = undefined; reload++ }}>Reload saved result</Button></div>
{:else if busy}
  <p class="row" role="status"><RefreshCw size={15} class="spin"/> Checking GitHub…</p>
{:else if !data || !settings}
  <p class="dim" role="status">Reading saved handoff…</p>
{:else if !settings.repository}
  <div class="block">
    <h3>GitHub is off for this project</h3>
    <p>{settings.can_bind ? 'Connect a repository to compare PRs.' : 'Ask the server owner to connect a repository in Settings → GitHub.'}</p>
    {#if settings.can_edit}
      <div><Button size="field" onclick={() => ws.navigate({ tab: 'Settings', settings: 'github' })}>GitHub settings</Button></div>
    {/if}
  </div>
{:else if pinned && !acceptsPR(pinned, data, settings.repository, pinned.number)}
  <p class="warn">Reconnect the original repository to check this PR.</p>
  {#if settings.can_bind}
    <div><Button size="field" onclick={() => ws.navigate({ tab: 'Settings', settings: 'github' })}>GitHub settings</Button></div>
  {/if}
{:else if editing && settings.can_edit}
  {#key settings.revision}
    <GitHubCI {settings} checks={receipt?.checks} cancel={() => editing = false}
      saved={() => { editing = false; data = undefined; reload++ }}/>
  {/key}
{:else}
  <section class="block" aria-label="Pull request">
    <div class="row wrap">
      <div class="grow">
        <span class="dim small">Approved round {round}</span>
        {#if pinned || receipt}
          <h3><a href={'https://github.com/' + settings.repository + '/pull/' + (pinned?.number ?? receipt?.number)}
            target="_blank" rel="noopener noreferrer">{pinned ? botLabel(pinned) : 'PR #' + receipt?.number + ' · ' + settings.repository} <ExternalLink size={13}/></a></h3>
          {#if pinned}<p class="dim">{settings.repository} · Locked {pinned.from} → {pinned.to}</p>{/if}
        {:else}
          <h3>{settings.repository}</h3>
        {/if}
      </div>
      {#if receipt && !replacing}
        <Button size="field" onclick={() => check(receipt!.number)} disabled={ws.stale}>
          <RefreshCw size={14}/> Refresh PR
        </Button>
      {:else if pinned}
        <Button variant="primary" size="field" onclick={() => check(pinned!.number)} disabled={ws.stale}>Check PR</Button>
      {/if}
    </div>
    {#if pinned && !receipt}
      <p>Check the original PR against this approved result.</p>
      {@render proof(null, data.tree, data.base)}
    {:else if replacing || !receipt}
      {#if receipt}
        <p>Switching keeps this PR and deletes older snapshots.</p>
      {:else}
        <p>Compare a PR with this result. The snapshot stays private.</p>
      {/if}
      <form class="row wrap" onsubmit={event => { event.preventDefault(); if (valid) void check(Number(number)) }}>
        <Field label="PR number" class="grow">
          <input bind:value={number} inputmode="numeric" placeholder={source ? 'Separate PR' : '42'} autocomplete="off"/>
        </Field>
        {#if replacing}
          <Button size="field" onclick={() => { replacing = false; number = '' }}>Cancel</Button>
        {/if}
        <Button type="submit" variant="primary" size="field" disabled={!valid || ws.stale}>{replacing ? 'Replace and check' : 'Check PR'}</Button>
      </form>
      {#if number && !valid}
        <p class="warn">{Number(number) === source?.number ? 'The original PR excludes the repair.'
          : Number(number) === receipt?.number ? 'This PR is already connected.' : 'Enter a PR number from 1 to 2147483647.'}</p>
      {/if}
      {@render proof(null, data.tree, data.base)}
    {:else}
      <div class="snapshot block">
        <div role="status">
          {const when = $derived(new Date(receipt.checked_ms).toLocaleString())}
          {#if outdated}
            <h3 class="row"><Status state="warning" size="heading" decorative/><span>Outdated snapshot · <time>{when}</time></span></h3>
            <p>{ws.stale ? 'Reconnect to confirm the saved result.' : receipt.stale ?
              pinned ? 'Recheck the source and settings before integration.' : 'Project settings changed. Refresh the PR to apply them.'
              : 'Couldn’t confirm the last attempt. Refresh the PR again.'}</p>
          {:else if receivedAt !== ws.receivedAt}
            <p class="dim">Updating saved result…</p>
          {:else}
            {#if receipt.ready}
              <h3 class="row"><Status state="done" size="heading" decorative/><span>Handoff ready as of <time>{when}</time></span></h3>
            {:else}
              <h3 class="row"><Status state="warning" size="heading" decorative/><span>{receipt.result === 'match' ? 'Required checks unresolved' : 'Handoff unconfirmed'} · <time>{when}</time></span></h3>
            {/if}
            <p>{pinned && receipt.result === 'changed' ? 'PR changed or closed. Check GitHub and sync.' : explanation[receipt.result]}</p>
          {/if}
        </div>
        {@render proof(receipt, data.tree, data.base)}
      </div>
    {/if}
  </section>
  <section class="block" aria-label="CI results">
    <div class="row wrap">
      <h3 class="grow">CI · {modes[settings.ci]}</h3>
      {#if settings.can_edit}
        <button class="link" onclick={() => editing = true}>Edit project CI</button>
      {/if}
    </div>
    {#if receipt && !outdated && !replacing}
      <GitHubResults result={receipt}/>
    {:else if settings.ci === 'required'}
      {#each settings.required as key}
        <p><bdi>{key.name}</bdi> <span class="dim small">{sourceLabel(key)}</span></p>
      {/each}
    {/if}
  </section>
  {#if !pinned && ((receipt && !replacing) || data.previous)}
    <div class="block small dim">
      {#if receipt && !replacing}
        <div><button class="link" onclick={() => replacing = true}>Switch PR</button></div>
      {/if}
      {#if data.previous}
        {const old = $derived(data.previous)}
        <details>
          <summary>Previous PR #{old.number} · {settings.repository} · {new Date(old.checked_ms).toLocaleString()}</summary>
          <div class="block">
            <p>{explanation[old.result]}</p>
            {@render proof(old, data.tree, data.base)}
            <GitHubResults result={old}/>
          </div>
        </details>
      {/if}
    </div>
  {/if}
{/if}

<style>
  .block { display: grid; grid-template-columns: minmax(0, 1fr); gap: 9px }
  h3:not(.good,.warn) { color: var(--ink) }
  time { display: inline-block }
  .snapshot { padding: 14px; border-radius: 9px; border: 1px solid var(--line); background: var(--canvas) }
  form { align-items: end }
  form :global(.field) { min-width: 100px }
  .link { min-height: 28px }
  dl { display: grid; grid-template-columns: auto minmax(0,1fr); gap: 4px 14px; margin: 0; font-size: 12px }
  dt { color: var(--dim) }
  dd { margin: 0 }
  code { user-select: all }
  summary { cursor: pointer; color: var(--accent) }
  details .block { margin-top: 8px }
  @media (max-width: 560px) {
    .snapshot { padding: 11px }
    dl { display: block }
    dd + dt { margin-top: 6px }
    .link { min-height: 32px }
  }
</style>
