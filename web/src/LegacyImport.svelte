<script lang="ts">
  import { Button, Card, Checkbox, SectionLabel, Status } from './lib/ui'
  import { onMount, untrack } from 'svelte'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import FileUp from '@lucide/svelte/icons/file-up'
  import { api, ApiError, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { readKnowledge, transfer, type Knowledge, type Report } from './legacy'
  import WorkspacePage from './WorkspacePage.svelte'
  import AdminNav from './AdminNav.svelte'
  import Dialog from './Dialog.svelte'
  import LegacyRecords from './LegacyRecords.svelte'
  import HelpLink from './HelpLink.svelte'

  const projectId = untrack(() => ws.project!.id)
  const base = '/projects/' + projectId + '/legacy/'
  const lifetime = new AbortController()
  let project = $derived(ws.project!)
  let version = $derived(JSON.stringify([project.name, project.path, project.mode, project.environment_revision,
    project.plan_revision, project.shared, ws.data!.conversations.length, ws.data!.decisions.length]))
  // The ADM chat may walk the owner through this; other chats mean work started.
  let occupied = $derived(project.shared || project.active_jobs || ws.data!.conversations.some(t => t.role !== 'ADM') || ws.data!.decisions.length ||
    ws.plan.streams.length || ws.plan.features.length || ws.plan.docs.length || ws.plan.flags.length)
  let observed = $state('')
  let changed = $derived(observed && observed !== version)
  let report = $state.raw<Report | null>()
  let preview = $derived(report?.state === 'preview')
  let current = $derived(report ? report.counts.decisions - report.counts.superseded : 0)
  let error = $state('')
  let confirming = $state(false)
  let file: Knowledge | undefined
  let picker = $state<HTMLInputElement>()
  // Live, so the summary stays true after the decisions are accepted.
  let pending = $derived(ws.data!.decisions.filter(d => d.imported && d.status === 'proposed').length)
  const count = (n: number, word: string) => n + ' ' + word + (n === 1 ? '' : 's')
  const progress = { report: 'Checking import status…', preview: 'Checking the file…', import: 'Importing records…', undo: 'Undoing import…' }
  let busy = $state<keyof typeof progress>()

  // Only a live, owner-scoped view can display a response or confirm a write.
  // Never replay an ambiguous write. The durable receipt is available on Refresh.
  async function run(action: keyof typeof progress, input?: File | boolean) {
    if (busy || action !== 'report' && (changed || ws.stale)) return
    const previous = report
    const start = version
    const signal = AbortSignal.any([lifetime.signal, AbortSignal.timeout(60_000)])
    busy = action
    confirming = false
    error = ''
    try {
      let result: Report | null
      if (action === 'report') {
        if (observed || ws.stale) await ws.refresh()
        if (lifetime.signal.aborted) return
        result = (await api<{ receipt: Report | null }>(base + 'report', undefined, signal)).receipt
        if (result !== null && (!result?.id || !['imported','undone'].includes(result.state))) throw new Error('Invalid receipt.')
      } else if (action === 'undo') {
        if (!previous?.can_undo || !previous.id) return
        result = await api<Report>(base + 'undo', { id: previous.id }, signal)
        if (result.state !== 'undone' || result.id !== previous.id) throw new Error('Invalid receipt.')
      } else {
        if (input instanceof File) file = await readKnowledge(input)
        if (lifetime.signal.aborted || start !== version || ws.stale) {
          file = undefined
          return
        }
        if (!file || action === 'import' && !previous?.token) throw new Error('Preview this file again.')
        const activate = action === 'import' ? previous!.activate : input === true
        result = await transfer(projectId, signal, file, activate, action === 'import' ? previous!.token : undefined)
      }
      if (lifetime.signal.aborted) return
      if (result && result.project.id !== projectId) throw new Error('The project changed.')
      if (result?.state === 'preview') {
        if (result.project.name !== project.name || result.project.path !== project.path || start !== version)
          throw new Error('The project changed. Refresh before choosing a file.')
      } else {
        file = undefined
        if (action !== 'report') await ws.refresh()
      }
      if (lifetime.signal.aborted) return
      observed = version
      report = result
    } catch (e) {
      if (lifetime.signal.aborted) return
      file = undefined
      const rejected = e instanceof ApiError && e.status < 500
      const retryFile = action === 'preview' && (!(e instanceof ApiError) || [400,413].includes(e.status))
      report = retryFile ? null : undefined
      error = !rejected && (action === 'import' || action === 'undo')
        ? 'Couldn’t confirm the ' + action + '. Refresh to check the receipt before trying again.'
        : message(e)
      if (!retryFile) void ws.refresh()
    } finally {
      if (!lifetime.signal.aborted) busy = undefined
    }
  }

  onMount(() => {
    void run('report')
    return () => { lifetime.abort(); file = undefined }
  })
  $effect(() => {
    if (changed || ws.stale) confirming = false
    // A rename followed by another rename back must not restore an old preview.
    if (changed && !busy) {
      file = undefined
      report = undefined
    }
  })
</script>

<svelte:window onpagehide={() => { lifetime.abort(); file = undefined; report = undefined }}
  onpageshow={e => { if (e.persisted) location.reload() }}/>

{#snippet target(name: string, path: string)}
  <div class="identity">
    <SectionLabel>Next project · {location.host}</SectionLabel>
    <strong><bdi>{name}</bdi></strong>
    <code class="dim">{path}</code>
  </div>
{/snippet}

<WorkspacePage title="Project admin">
  {#snippet actions()}
    <Button disabled={!!busy} onclick={() => run('report')}>
      <RefreshCw size={14} class={busy ? 'spin' : ''}/> Refresh
    </Button>
  {/snippet}
  <AdminNav/>
  <div class="fields">
    {#if error}<p role="alert" class="alert">{error}</p>{/if}
    {#if busy}
      <p class="dim" role="status">{progress[busy]}</p>
    {:else if changed || ws.stale}
      <p class="warn" role="status">{changed ? 'The project changed.' : 'Connection interrupted.'} Refresh to check the latest receipt before continuing.</p>
    {:else if report === undefined}
      <p class="dim">Refresh to check import status.</p>
    {:else if !report || report.state === 'undone'}
      {#if report}
        <p class="row wrap" role="status"><Status state="done" decorative/> Import undone · {report.source.name} · {timestamp(report.undone_at!, true)}</p>
      {/if}
      <Card as="section" pad>
        <div class="row wrap">
          <h2 class="grow">Import from v1</h2>
          <HelpLink page="admin" section="transfer-v1-project-knowledge" label="How importing works"/>
        </div>
        {@render target(project.name, project.path)}
        {#if occupied}
          <p class="warn">Choose an empty personal project before inviting anyone or starting work.</p>
        {:else}
          <p>v1 on this server? Ask DevOps to onboard it: it exports, checks and imports for you. From another machine, pause v1 and make the JSON there.</p>
          <code class="command">./scripts/subfloor-v1-export --from V1_REPO v1-backup.db --output knowledge.json</code>
          <div class="row wrap">
            <input hidden type="file" accept=".json,application/json" aria-label="Reviewed knowledge JSON" bind:this={picker}
              onchange={e => {
                const selected = e.currentTarget.files?.[0]
                e.currentTarget.value = ''
                if (selected) void run('preview', selected)
              }}/>
            <Button variant="primary" size="lg" onclick={() => picker?.click()}><FileUp size={16}/> Choose JSON</Button>
            <small class="dim">Upload to {location.host} · 16 MiB max</small>
          </div>
        {/if}
      </Card>
      {#if report}
        <h3>Removed by undo</h3>
        {#key report}<LegacyRecords {report}/>{/key}
      {/if}
    {:else}
      <Card as="section" pad>
        <div class="row wrap">
          <div class="grow row wrap heading">
            <h2 class="grow row" aria-live="polite">
              {#if preview}Preview{:else}<Status state="done" size="heading" decorative/> Import complete{/if}
            </h2>
          </div>
          {#if preview}
            <Button onclick={() => run('report')}>Discard preview</Button>
            <Button variant="primary" onclick={() => confirming = true}>Import records</Button>
          {:else if report.can_undo}
            <Button variant="danger" onclick={() => confirming = true}>Undo import</Button>
          {/if}
        </div>
        <div class="pair">
          <div class="identity">
            <SectionLabel>v1 source</SectionLabel>
            <strong><bdi>{report.source.name}</bdi></strong>
            <code class="dim">{report.bytes.toLocaleString()} bytes · JSON {report.file_sha256.slice(0, 12)}</code>
          </div>
          {@render target(report.project.name, report.project.path)}
        </div>
        {#if preview}
          <p>Future chats may use roadmap details and linked drafts.</p>
          {#if report.counts.changed}
            <p class="warn">{count(report.counts.changed, 'record')} changed to fit Next, with no text lost. Filter records by Changed to see each.</p>
          {/if}
          {#if current}
            <div class="choice">
              <Checkbox checked={report.activate} onchange={e => run('preview', e.currentTarget.checked)}>
                Activate all current decisions ({current})
              </Checkbox>
              <p class={report.activate ? 'warn' : 'dim'}>{report.activate
                ? 'Agents may receive these decisions.' : 'Import as proposals by default.'}</p>
              {#if report.counts.crowded_features}
                <p class={report.activate ? 'warn' : 'dim'}>{report.counts.crowded_features}
                  {report.counts.crowded_features === 1 ? 'feature has' : 'features have'} more decisions than one run takes
                  (20 or 16 KiB). Retire some before working there.</p>
              {/if}
            </div>
          {/if}
        {:else}
          {const c = $derived(report.counts)}
          <div>
            <p>Imported {count(c.features, 'feature')}, {count(c.documents + c.checklists + (c.flag_documents ?? 0) + (c.extra_documents ?? 0), 'doc')}, {count(c.decisions, 'decision')} and {count(c.flags, 'flag')}.</p>
            {#if pending || c.checklists}
              <p>{[pending && count(pending, 'decision') + (pending === 1 ? ' needs' : ' need') + ' your OK.', c.checklists && count(c.checklists, 'task list') + ' hidden in Docs.'].filter(Boolean).join(' ')}</p>
            {/if}
            <p class="dim small">Verified · {timestamp(report.imported_at!, true)} · {report.can_undo ? 'Undo before edits, sharing or work.' : 'Undo unavailable. The project changed.'}</p>
          </div>
          <div class="row wrap">
            {#if pending}
              <Button variant="primary" onclick={() => ws.navigate({ tab: 'Decisions', filter: 'imported', stream: undefined })}>Review decisions</Button>
            {/if}
            <Button onclick={() => ws.navigate({ tab: 'Docs', stream: undefined })}>Open Docs</Button>
            <button class="link" onclick={() => ws.navigate({ admin: 'Environments', target: undefined })}>Check dev settings</button>
          </div>
        {/if}
        <details>
          <summary>File details and exclusions · {report.counts.checklists} {report.counts.checklists === 1 ? 'checklist' : 'checklists'}</summary>
          <div class="metadata">
            {#if report.id}<code>Receipt {report.id}</code>{/if}
            <code>Backup SHA-256 {report.source.sha256}</code>
            <code>JSON SHA-256 {report.file_sha256}</code>
            <p>Frozen and retired counts can overlap. Tasks become checklist documents.</p>
            {#if report.counts.flag_documents}<p>{report.counts.flag_documents} long {report.counts.flag_documents === 1 ? 'flag keeps its' : 'flags keep their'} full text in a linked doc.</p>{/if}
            {#if report.counts.changed}<p>{count(report.counts.changed, 'record')} changed to fit Next. Filter by Changed to see how.</p>{/if}
            <div class="row wrap">
              {#each Object.entries(report.skipped) as [key, count]}<span>{count} {key.replaceAll('_', ' ')}</span>{/each}
            </div>
          </div>
        </details>
      </Card>
      {#key report}<LegacyRecords {report}/>{/key}
    {/if}
  </div>
</WorkspacePage>

{#if confirming && report && !changed && !ws.stale}
  <Dialog title={preview ? 'Import into this repo?' : 'Undo this import?'} close={() => confirming = false}>
    <div class="fields">
      {@render target(project.name, project.path)}
      <p><bdi>{report.source.name}</bdi> · JSON <code>{report.file_sha256.slice(0,12)}</code></p>
      {#if preview}
        {#if current}
          <p class={report.activate ? 'warn' : 'dim'}>{report.activate
            ? 'Activate all ' + current + ' decisions for agents.'
            : 'Keep ' + current + ' decisions as proposals.'}</p>
        {/if}
        <p>Undo before edits, sharing or work.</p>
      {:else}
        <p>Remove all imported records and checklists?</p>
      {/if}
      <div class="actions">
        <Button data-focus onclick={() => confirming = false}>Cancel</Button>
        <Button variant={preview ? 'primary' : 'danger'} onclick={() => run(preview ? 'import' : 'undo')}>
          {preview ? 'Confirm import' : 'Confirm undo'}
        </Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .fields { font-size: 13px; overflow-wrap: anywhere }
  .pair { display: grid; grid-template-columns: repeat(2, minmax(0,1fr)); gap: 12px }
  .identity { display: grid; gap: 3px }
  .identity strong { font-size: 14px }
  code { font-size: 12px }
  .command { display: block; padding: 8px 10px; background: var(--bg); border-radius: 6px; user-select: all }
  input[type=file] { display: none }
  .choice { padding: 12px 14px; background: var(--bg); border-radius: 8px }
  .choice p { font-size: 12px; margin-top: 4px }
  summary { cursor: pointer }
  details { font-size: 12px; color: var(--soft) }
  summary { color: var(--accent) }
  .metadata { margin-top: 10px; display: grid; gap: 6px }
  .metadata span { margin-right: 10px }
  @media (max-width: 680px) {
    .pair { grid-template-columns: minmax(0,1fr) }
    .heading { flex-basis: 100% }
  }
</style>
