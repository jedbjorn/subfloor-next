<script lang="ts">
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import { api, ApiError, message, timestamp } from './api'
  import { attention } from './attention.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Card, SectionLabel, Status, type StatusState } from './lib/ui'

  // Admin → Server: the running version, the last check and, when a newer
  // version exists, Update or Update when idle. The update restarts the server;
  // this card keeps asking until the next server answers, then shows the result once.
  type Snapshot = {
    running: { version: string; revision: string | null; kind: 'clone' | 'archive' | null; label: string }
    supported: boolean
    checked_at: number | null
    problem: string | null
    available: { version?: string; revision?: string; commits?: number } | null
    note: string | null
    notice: boolean
    idle: boolean
    progress: 'waiting' | 'preparing' | 'restarting' | null
    outcome: { ok: boolean; message: string } | null
  }
  type Action = 'check' | 'update' | 'update-when-idle' | 'cancel' | 'seen'

  const kinds = { clone: 'Clone', archive: 'Release install' }
  const steps = {
    waiting: 'Waiting for running work to finish.',
    preparing: 'Preparing the update. The server keeps running.',
    restarting: 'Restarting the server. This page reconnects by itself.',
  }
  // Said instead once a step takes longer than it usually does.
  const slow = {
    waiting: steps.waiting,
    preparing: 'Still preparing the update. This can take several minutes. The server keeps running.',
    restarting: 'Still restarting. A busy server takes longer. This page reconnects by itself.',
  }
  const usual = 30_000
  let data = $state.raw<Snapshot>()
  let posting = $state<Action>()
  let error = $state('')
  let outcome = $state.raw<Snapshot['outcome']>(null)
  // Set when an update was started here or is in flight: a missing server is then expected.
  let following = $state(false)
  let lost = $state(false)
  let loaded = ''
  let updating = $derived(following || !!data?.progress)
  let step = $derived(lost ? 'restarting' : data?.progress ?? 'preparing')
  let long = $state(false)

  function apply(next: Snapshot) {
    // A new build serves new web assets: load them, and the result shows there.
    if (loaded && next.running.label !== loaded) {
      location.reload()
      return
    }
    loaded = next.running.label
    lost = false
    data = next
    if (!next.progress) following = false
    if (next.outcome) outcome = next.outcome
    if (next.outcome || next.notice) void seen()
  }

  async function seen() {
    try {
      await api('/server-update', { action: 'seen' })
      attention.refresh(true)
    } catch { /* Shown again next time. */ }
  }

  async function read(signal?: AbortSignal) {
    try {
      apply(await api<Snapshot>('/server-update', undefined, AbortSignal.any([signal ?? new AbortController().signal, AbortSignal.timeout(8000)])))
      error = ''
    } catch (e) {
      if (signal?.aborted) return
      if (updating) lost = true
      else error = message(e)
    }
  }

  async function act(action: Action) {
    if (posting) return
    posting = action
    error = ''
    outcome = null
    try {
      if (action === 'update' || action === 'update-when-idle') following = true
      apply(await api<Snapshot>('/server-update', { action }, AbortSignal.timeout(120000)))
    } catch (e) {
      if (action === 'update' || action === 'update-when-idle') following = false
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t confirm the request. Check the version before trying again.'
    } finally { posting = undefined }
  }

  // Follow workspace events; while an update runs, ask every two seconds.
  $effect(() => {
    ws.receivedAt
    const controller = new AbortController()
    void read(controller.signal)
    return () => controller.abort()
  })
  $effect(() => {
    if (!updating) return
    const timer = setInterval(() => void read(), 2000)
    return () => clearInterval(timer)
  })

  $effect(() => {
    void step
    long = false
    if (!updating) return
    const timer = setTimeout(() => long = true, usual)
    return () => clearTimeout(timer)
  })

  let checked = $derived(data?.checked_at ? new Date(data.checked_at * 1000).toISOString() : '')
  let newer = $derived(data?.available?.version ? 'Version ' + data.available.version + ' is available.'
    : data?.available?.commits === 1 ? '1 new commit (' + data.available.revision + ') is available.'
    : data?.available ? data.available.commits + ' new commits (' + data.available.revision + ') are available.' : '')
</script>

<!-- The one place this card shows a status line: the state and its words. -->
{#snippet status(text: string, state: StatusState, alert = false)}
  <p class="line" role={alert ? 'alert' : 'status'}><Status {state} label={text} written/></p>
{/snippet}

<Card as="section" pad aria-label="Server version" class="server-update">
  <div class="row wrap">
    <div class="grow">
      <SectionLabel as="h2">Version</SectionLabel>
      {#if data}
        <p class="row wrap">
          <strong>Subfloor Next {data.running.label}</strong>
          {#if data.running.kind}<span class="dim small">{kinds[data.running.kind]}</span>{/if}
          <span class="dim small">{checked ? 'Checked ' + timestamp(checked) : 'Not checked yet'}</span>
        </p>
      {:else if !error}
        <p class="dim" role="status">Reading the version…</p>
      {/if}
    </div>
    {#if data?.supported}
      <Button disabled={!!posting || updating} onclick={() => act('check')}>
        <RefreshCw size={14} class={posting === 'check' ? 'spin' : ''}/> Check now
      </Button>
    {/if}
  </div>
  {#if updating}
    <div class="row progress" role="status" aria-live="polite">
      <span class="grow"><Status state={step === 'waiting' ? 'waiting' : 'working'}
        label={(long ? slow : steps)[step]} written/></span>
      {#if step === 'waiting'}
        <Button disabled={!!posting} onclick={() => act('cancel')}>Cancel waiting</Button>
      {/if}
    </div>
  {:else if data?.available}
    <div class="row wrap available">
      <div class="grow">
        <strong>{newer}</strong>
        <p class="dim small">{data.note}</p>
      </div>
      <div class="row wrap">
        <Button variant="primary" disabled={!!posting} onclick={() => act('update')}>Update</Button>
        <Button disabled={!!posting} onclick={() => act('update-when-idle')}>Update when idle</Button>
      </div>
    </div>
  {/if}
  {#if outcome && !updating}{@render status(outcome.message, outcome.ok ? 'done' : 'failed')}{/if}
  {#if data?.problem && !updating}{@render status(data.problem, 'warning')}{/if}
  {#if error}{@render status(error, 'failed', true)}{/if}
</Card>

<style>
  :global(.server-update) { margin-bottom: var(--section-gap); font-size: 13px }
  .progress, .available { border-top: 1px solid var(--line); padding-top: 12px }
  .available > .grow { flex-basis: 290px }
  .available p { margin-top: 4px }
  .line { margin-top: 12px }
</style>
