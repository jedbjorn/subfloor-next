<script lang="ts">
  import { Button, Field, Status, Stop } from './lib/ui'
  import { integrationState } from './statusMap'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import { api, ApiError, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { acceptsPR, botLabel, modes, sourceLabel, type BotSource } from './github'
  import { decisions, statuses, type Decision, type Preview } from './integration'
  import IntegrationTarget from './IntegrationTarget.svelte'
  import IntegrationProof from './IntegrationProof.svelte'

  let { runId, source }: { runId: string; source?: BotSource } = $props()
  let path = $derived('/runs/' + runId + '/acceptance')
  let data = $state.raw<Preview>()
  let latest = $derived(data?.checks[0])
  let active = $derived(latest?.status === 'queued' || latest?.status === 'running')
  let preview = $state(false)
  let number = $state('')
  let decision = $state<Decision | ''>('')
  let valid = $derived(number ? /^[1-9]\d*$/.test(number) && Number(number) <= 2147483647 &&
    data && acceptsPR(source, data, data.github.repository, Number(number)) : data?.github.ci !== 'required')
  let reload = $state(0)
  let receivedAt = $state(0)
  let changed = $state(false)
  let busy = $state(false)
  let error = $state('')
  // Buttons stay active while this rereads in the background, or a click at
  // that moment is lost. The host refuses a revision that moved on.
  let locked = $derived(busy || ws.stale)
  let pending = $derived(locked || receivedAt !== ws.receivedAt)
  let history = $state(false)

  function original(view: Preview) {
    const { github } = view
    return source && !view.blocked && view.tree === source.tree && github.head === source.head &&
      github.number === source.number && acceptsPR(source, view, github.repository, source.number)
  }

  // A refresh reads local state only. Don't let a background update silently
  // substitute a new commit or command under the operator's pointer.
  $effect(() => {
    const snapshot = ws.receivedAt
    reload
    if (busy || error || ws.stale) return
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    api<Preview>(path, undefined, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])).then(next => {
      if (controller.signal.aborted) return
      if (next.revision !== data?.revision) {
        changed = !!data && !active && (preview || !latest) && next.checks[0]?.id === latest?.id
        if (data && next.checks[0]?.id !== latest?.id) preview = false
        decision = ''
        number = original(next) ? String(next.github.number) : ''
      }
      receivedAt = snapshot
      data = next
      if (active || latest?.current) {
        timer = setTimeout(() => { if (!document.hidden) reload++ }, active ? 1500 : 30000)
      }
    }).catch(() => {
      if (!controller.signal.aborted) {
        data = undefined
        error = 'Couldn’t read this integration. Refresh to check access and the latest result.'
      }
    })
    return () => { controller.abort(); clearTimeout(timer) }
  })

  function refresh(showPreview: boolean) {
    preview = showPreview
    error = ''
    data = undefined
    reload++
  }

  async function submit(action: 'check' | 'cancel' | 'decision') {
    if (locked || !data || error) return
    const { commit, revision } = data
    const id = latest?.id
    if (action === 'check' && (!valid || changed || !commit || data.blocked || active)) return
    if (action === 'decision' && (!latest?.current || !decision || latest.commit !== commit)) return
    if (action === 'cancel' && !active) return
    const body = action === 'cancel' ? { id } : {
      request_id: crypto.randomUUID(), revision, commit,
      ...(action === 'decision' ? { id, decision } : { number: number ? Number(number) : null }),
    }
    busy = true
    preview = history = false
    data = undefined
    try {
      await api(path + (action === 'check' ? '' : '/' + action), body, AbortSignal.timeout(20000))
    } catch (e) {
      error = e instanceof ApiError && e.status === 409
        ? 'The handoff, checkout or dev settings changed. Refresh and review the details again.'
        : 'Couldn’t confirm the request. Refresh to see the saved result before trying again.'
    } finally {
      // Re-read the latest receipt after a successful request. A lost reply
      // requires a refresh, never an automatic retry of the command or record.
      busy = false
    }
  }
</script>

<div class="row wrap">
  <h3 class="grow">Integration on dev</h3>
  <button class="link" disabled={busy || ws.stale} onclick={() => refresh(preview)}>
    <RefreshCw size={14}/> Refresh
  </button>
</div>

{#if ws.stale}
  <p class="warn" role="status">Reconnect to confirm the checkout and saved evidence.</p>
{:else if error}
  <p class="alert" role="alert">{error}</p>
{:else if !data}
  <p role="status" class="dim">{busy ? 'Confirming request…' : 'Reading the server checkout…'}</p>
{:else}
  {#if latest && (!preview || active)}
    <section class="block" aria-label="Latest check">
      <div class="row wrap">
        <div class="grow" role="status">
          <h3>
            <Status state={integrationState(latest, active, pending)} size="heading" live={false} decorative/>
            {#if latest.current && pending}Refreshing evidence…
            {:else}{latest.stale ? 'Historical · ' : ''}{statuses[latest.status]}{/if}
          </h3>
          {const when = $derived(latest.finished_at ?? latest.created_at)}
          <time class="dim small" datetime={when}>{timestamp(when, true)}</time>
        </div>
        {#if active}
          <Stop size="field" label="Cancel check" stopping={latest.cancel_requested} disabled={locked} onclick={() => submit('cancel')}/>
        {:else}
          <Button size="field" onclick={() => refresh(true)}>Check again</Button>
        {/if}
      </div>
      <IntegrationProof check={latest}/>
    </section>
    {#if latest.current && latest.commit === data.commit}
      <section class="block operator">
        <div>
          <strong>Operator record · <code>{latest.commit.slice(0, 10)}</code></strong>
          <p>You handle deployment.</p>
        </div>
        <div class="row wrap">
          <select class="grow" aria-label="Operator record" bind:value={decision} disabled={locked}>
            <option value="">{latest.decisions.length ? 'Update decision…' : 'Choose a decision…'}</option>
            {#each Object.entries(decisions) as [key, label]}
              <option value={key} disabled={key === latest.decisions[0]?.decision}>{label}</option>
            {/each}
          </select>
          <Button size="field" disabled={locked || !decision} onclick={() => submit('decision')}>Confirm record</Button>
        </div>
        {#if decision === 'needed' && data.maintenance}
          <p class="small dim">With ntfy on, confirming sends a deployment reminder.</p>
        {/if}
      </section>
    {/if}
  {:else}
    {const github = $derived(data.github)}
    <section class="block" aria-label="Check preview">
      <p>Verify committed HEAD in isolation.</p>
      {#if data.blocked}
        <p class="warn" role="status">{data.commit === data.base ? 'Server HEAD is still the reviewed base. Integrate the change first.' : data.blocked}</p>
      {/if}
      <IntegrationTarget source={data}/>
      {#if github.repository && !data.blocked}
        <div class="row wrap">
          <Field label="Merged PR number" class="grow">
            <input bind:value={number} placeholder={github.ci === 'required' ? 'Required' : 'Optional'} inputmode="numeric" autocomplete="off"/>
          </Field>
          <div class="grow">
            <strong>{github.repository}</strong>
            <p class="dim">CI · {modes[github.ci]}</p>
            {#if github.number && Number(number) !== github.number && acceptsPR(source, data, github.repository, github.number)}
              <button class="link previous" onclick={() => number = String(github.number)}>
                Use {source && original(data) ? botLabel(source) : 'PR #' + github.number + ' · ' + github.repository}
              </button>
            {/if}
          </div>
        </div>
        {#if number && !valid}
          <p class="warn">{source && data.tree === source.tree ? 'Check the original PR and repository.'
            : Number(number) === source?.number ? 'The original PR excludes the repair.'
            : 'Enter a PR number from 1 to 2147483647.'}</p>
        {:else if number || github.ci === 'required'}
          <p>Check the merged PR{github.ci === 'off' ? '' : ' and its commit’s CI'} before and after the dev run.</p>
          {#each github.required as key}
            <p><bdi>{key.name}</bdi> <span class="dim small">· {sourceLabel(key)}</span></p>
          {/each}
          {#if github.head && github.number === Number(number)}
            <p class="small dim">Recorded PR head · <code>{github.head}</code></p>
          {/if}
        {:else}
          <p class="dim">Leave blank to skip GitHub and CI.</p>
        {/if}
      {:else if !data.blocked}
        <p class="dim">Local Git only · No GitHub or CI checks</p>
      {/if}
      {#if changed}
        <p class="warn" role="status">The checkout or settings changed. Refresh to confirm the new details.</p>
      {:else if latest?.current}
        <p class="warn">Starting a new check moves the current result to history.</p>
      {/if}
      <div class="actions">
        {#if latest}<button class="link" onclick={() => refresh(false)}>Back to result</button>{/if}
        <Button variant="primary" size="field" disabled={locked || changed || !valid || !data.commit || !!data.blocked}
          onclick={() => submit('check')}>Check integration on dev</Button>
      </div>
    </section>
  {/if}
  {#if data.checks.length > 1}
    <details bind:open={history}>
      <summary>Earlier checks · {data.checks.length - 1}</summary>
      {#if history}
        {#each data.checks.slice(1) as check (check.id)}
          <details class="earlier">
            <summary>{statuses[check.status]} · <code>{check.commit.slice(0, 10)}</code> · {timestamp(check.finished_at ?? check.created_at, true)}</summary>
            <div class="block"><IntegrationProof {check}/></div>
          </details>
        {/each}
      {/if}
    </details>
  {/if}
{/if}

<style>
  .previous { max-width: 100%; text-align: left; white-space: normal }
  .block { display: grid; grid-template-columns: minmax(0, 1fr); gap: 9px }
  .operator { background: var(--canvas); border: 1px solid var(--line); padding: 14px; border-radius: 9px }
  .operator select { background: var(--panel); min-width: 185px }
  h3:not(.good,.warn,.bad,.accent), strong { color: var(--ink) }
  .link { min-height: 28px }
  .row :global(.field) { min-width: 130px }
  summary { cursor: pointer; color: var(--accent) }
  .earlier { border-top: 1px solid var(--line); padding-top: 9px }
  .earlier, .earlier .block { margin-top: 10px }
  @media (max-width: 560px) {
    .operator { padding: 11px }
    .operator :global(.btn), .actions :global(.btn) { flex: auto }
    .link { min-height: 32px }
  }
</style>
