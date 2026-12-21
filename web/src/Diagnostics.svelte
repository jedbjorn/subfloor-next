<script lang="ts">
  import { onDestroy } from 'svelte'
  import Activity from '@lucide/svelte/icons/activity'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import ArrowUp from '@lucide/svelte/icons/arrow-up'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import RetrySubmission from './RetrySubmission.svelte'
  import { api, ApiError } from './api'
  import { age, categories, comparison, example, question, signed, utc, valid, type Summary, type Snapshot } from './diagnostics'
  import { createAskDraft } from './drafts'
  import { models } from './models.svelte'
  import { workspace as ws } from './workspace.svelte'

  const project = ws.project!.id
  const path = '/projects/' + project + '/diagnostics'
  const key = [ws.data!.user, project, 'diagnostics', crypto.randomUUID()].join('/')
  let request: AbortController | undefined
  let open = $state(false)
  let report = $state.raw<Summary>()
  let confirming = $state(false)
  let busy = $state(false)
  let error = $state('')
  let cleared = $state(false)
  let copied = $state<'command' | 'example' | 'failed'>()
  let draft = $state<ReturnType<typeof createAskDraft>>()
  let editing = $state(false)
  let pending = $derived(ws.pending[key])
  let issue = $derived(!draft || pending ? undefined : editing ? 'Apply or cancel the model edit before sending.'
    : models.resolve('ADM', draft.selection).issue)

  function discard() {
    draft = undefined
    editing = false
    confirming = false
    error = ''
    delete ws.pending[key]
  }
  function close() {
    request?.abort()
    open = false
    report = undefined
    discard()
  }
  onDestroy(close)

  async function copy(source: Summary, kind: 'command' | 'example') {
    const text = kind === 'example' ? example(source)
      : `./scripts/subfloor cli diagnostics import ${project} --revision ${source.revision} < safe-export.json`
    try {
      await navigator.clipboard.writeText(text)
      if (source === report) copied = kind
    } catch { if (source === report) copied = 'failed' }
  }

  async function load(action: 'read' | 'clear' | 'draft' | 'send' = 'read') {
    if (busy || (action === 'send' && (!draft?.prompt.trim() || issue))) return
    const { signal } = request = new AbortController()
    const revision = report?.revision
    const submission = action === 'send' && draft ? pending ?? {
      role: 'ADM' as const, kind: draft.kind, prompt: draft.prompt.trim(), conversation_id: null,
      selection: models.request('ADM', draft.selection), wake_on_jobs: false,
    } : undefined
    open = busy = true
    error = ''
    cleared = false
    copied = undefined
    try {
      const clear = action === 'clear'
      const next = await api<Summary>(path + (clear ? '/clear' : ''), clear ? { revision } : undefined,
        AbortSignal.any([signal, AbortSignal.timeout(15_000)]))
      if (signal.aborted) return
      if (!valid(next, project) || ws.project?.id !== project || ws.route.project !== project ||
          ws.project.role !== 'admin' || !ws.data?.can_maintain || ws.stale) throw new Error()
      if (action === 'draft' || action === 'send') {
        if (!next.current || next.revision !== revision) throw new ApiError(409, '')
        if (submission) {
          try {
            await ws.send(key, submission, { fromPreview: true })
            close()
          } catch {
            if (signal.aborted) delete ws.pending[key]
            else error = 'Couldn’t start a chat. Check access and model settings before trying again.'
          }
          return
        }
        // Keep this preview out of the regular chat composer and its saved drafts.
        draft = createAskDraft('ADM', question(next))
      }
      report = next
      cleared = clear
      confirming = false
    } catch (e) {
      if (signal.aborted) return
      discard()
      report = undefined
      error = e instanceof ApiError && e.status === 409
        ? 'The summary changed or expired. Refresh to review it.'
        : action === 'clear' ? 'Couldn’t confirm removal. Refresh to check the summary.'
        : 'Summary unavailable. Check your access and refresh.'
    } finally { busy = false }
  }
</script>

<button class="btn" aria-haspopup="dialog" onclick={() => load()}>
  <Activity size={15} class="accent"/> Production health
</button>

{#snippet windowInfo(label: string, w: Snapshot)}
  <div class="window">
    <h3 class="eyebrow">{label} · {w.window_minutes} min</h3>
    <div class="row wrap reading">
      <strong class={{ bad: w.availability === 'down', warn: ['unknown', 'degraded'].includes(w.availability) }}>
        {w.availability}
      </strong>
      <code>v{w.version}</code>
    </div>
    <div>Ended {utc(w.observed_at)}</div>
    <div>Coverage · <span class={{ warn: w.coverage !== 'complete' }}>{w.coverage}</span></div>
  </div>
{/snippet}

{#if open}
  <Dialog title={draft ? 'Ask ADM' : confirming ? 'Clear summary?' : 'Production health'} close={() => { if (!busy) close() }}>
    {#snippet actions()}
      {#if !draft && !confirming}
        <button class="icon" aria-label="Refresh summary" title="Refresh summary" disabled={busy} onclick={() => load()}>
          <RefreshCw size={15} class={busy ? 'spin' : ''}/>
        </button>
      {/if}
    {/snippet}
    <div class="fields" inert={busy} aria-busy={busy}>
      {#if draft}
        <div>
          <h3>{ws.project!.name} · Private, read-only chat</h3>
          <p>Send only redacted text. Model fees may apply. Sent text stays in private chat.
            <HelpLink page="admin" section="bring-in-a-production-health-summary"/></p>
        </div>
        <label class="field">Message to ADM
          <textarea rows="18" bind:value={draft.prompt} disabled={!!pending} spellcheck="false" autocomplete="off"></textarea>
        </label>
        {#if pending}
          <RetrySubmission request={pending} disabled={busy} changed={false} retry={() => load('send')}
            discard={() => { delete ws.pending[key]; error = '' }}/>
        {:else}
          <ModelPicker role="ADM" inlineChat bind:selection={draft.selection} bind:editing/>
          {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
          {#if error}<p class="alert" role="alert">{error}</p>{/if}
        {/if}
        <div class="actions">
          <button class="btn" onclick={discard}>Discard draft</button>
          {#if !pending}
            <button class="btn primary" disabled={!draft.prompt.trim() || !!issue || busy} onclick={() => load('send')}>
              <ArrowUp size={15}/>{busy ? 'Sending…' : 'Send to ADM'}
            </button>
          {/if}
        </div>
      {:else if confirming}
        <h3>{ws.project!.name}</h3>
        <p>Delete all imported windows permanently? Private chats and external exports stay.</p>
        <div class="actions">
          <button class="btn" onclick={discard}>Cancel</button>
          <button class="btn danger" onclick={() => load('clear')}>Clear summary</button>
        </div>
      {:else if error}
        <p class="alert" role="alert">{error}</p>
      {:else if report}
        <div>
          <h3>{ws.project!.name}</h3>
          {#if report.current}<p class="dim small">Windows expire 24 hours after observation.</p>{/if}
        </div>
        {#if report.current}
          <section aria-label="Reported availability and version">
            <div class="stamp small">Imported · {age(report.age_seconds!)} old at {utc(report.server_time)}</div>
            <div class="windows">
              {@render windowInfo('Latest', report.current)}
              {#if report.previous}{@render windowInfo('Prior', report.previous)}{/if}
            </div>
          </section>
          <div>
            <table aria-label="Reported error counts">
              <thead>
                <tr>
                  <th scope="col">Errors</th><th scope="col">Latest</th>
                  {#if report.previous}<th scope="col">Prior</th>{/if}
                  {#if report.delta}<th scope="col">Change</th>{/if}
                </tr>
              </thead>
              <tbody>
                {#each categories as key}
                  <tr>
                    <th scope="row">{key}</th><td>{report.current.errors[key]}</td>
                    {#if report.previous}<td>{report.previous.errors[key]}</td>{/if}
                    {#if report.delta}<td class={{ warn: report.delta[key] > 0 }}>{signed(report.delta[key])}</td>{/if}
                  </tr>
                {/each}
              </tbody>
            </table>
            <p class={['small', report.delta ? 'dim' : 'warn']}>{comparison[report.comparison]}</p>
          </div>
          <p class="small dim">Ask ADM opens a draft for review.</p>
          <div class="actions">
            <button class="btn danger" onclick={() => confirming = true}>Clear summary</button>
            <button class="btn primary" onclick={() => load('draft')}>Ask ADM</button>
          </div>
        {:else}
          <p role="status">{cleared ? 'Summary cleared.' : 'No imported summary in the last 24 hours.'}</p>
        {/if}
        <div class="import">
          <p>Import redacted totals only. No logs, credentials or personal data.
            <HelpLink page="admin" section="bring-in-a-production-health-summary"/></p>
          <div class="row wrap" aria-live="polite">
            <button class="link" onclick={() => copy(report!, 'command')}>
              {copied === 'command' ? 'Command copied' : 'Copy import command'}
            </button>
            <button class="link" onclick={() => copy(report!, 'example')}>
              {copied === 'example' ? 'Example copied' : 'Copy example'}
            </button>
          </div>
          {#if copied === 'failed'}
            <p class="warn" role="status">Copy failed. See Docs.</p>
            <p>Project · <code>{project}</code></p>
            <p>Revision · <code>{report.revision}</code></p>
          {/if}
        </div>
      {:else}
        <p class="dim" role="status">Reading imported summary…</p>
      {/if}
    </div>
  </Dialog>
{/if}

<style>
  .fields { font-size: 13px; overflow-wrap: anywhere; gap: 14px }
  .stamp { margin-bottom: 8px; color: var(--soft) }
  .windows { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0,1fr); gap: 8px }
  .window { padding: 12px; background: var(--bg); border: 1px solid var(--line); border-radius: 9px; font-size: 12px; color: var(--dim) }
  .reading { color: var(--ink); margin: 4px 0; font-size: 15px; row-gap: 0 }
  .reading code { font-size: 12px }
  .reading strong, tbody th { text-transform: capitalize }
  table { width: 100%; border-collapse: collapse; font-variant-numeric: tabular-nums; margin-bottom: 6px }
  th, td { padding: 5px 0; border-bottom: 1px solid var(--line); text-align: right }
  th { font-weight: 500; color: var(--soft) }
  thead th { font-size: 12px; color: var(--dim) }
  th:first-child { text-align: left }
  td { overflow-wrap: normal }
  .import { border-top: 1px solid var(--line); padding-top: 12px }
  .import button { min-height: 32px }
  textarea { max-height: 46dvh }
  @media (max-width: 500px) {
    .window { padding: 8px }
    .reading { flex-direction: column; align-items: flex-start }
    textarea { font-size: 16px }
    table { font-size: 12px }
  }
  @media (max-width: 365px) {
    table { font-size: 11px }
    .actions { gap: 6px }
    .actions .btn { padding: 0 8px }
  }
</style>
