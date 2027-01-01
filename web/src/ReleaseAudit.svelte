<script lang="ts">
  import { api, message, timestamp } from './api'
  import { attention } from './attention.svelte'
  import LeakCard from './LeakCard.svelte'
  import { auditLine, auditModels, auditRead, auditSkipped, auditStates, type Audit, type AuditReport } from './releaseAudit'
  import { Status } from './lib/ui'
  import { workspace as ws } from './workspace.svelte'

  // The audit after a release: where it stands in one line, and its report.
  let { audit }: { audit: Audit } = $props()
  const id = $props.id()
  let open = $state(false)
  let report = $state.raw<AuditReport>()
  let busy = $state(false)
  let error = $state('')
  let reported = $derived(audit.portion > 0 || audit.found > 0 || audit.status === 'done')
  let leaks = $derived(report?.findings.filter(f => !f.harmless) ?? [])
  let harmless = $derived(report?.findings.filter(f => f.harmless) ?? [])
  const clock = (ms: number) => timestamp(new Date(ms).toISOString())

  // Again with every portion, so that a finding shows while it still reads.
  $effect(() => {
    const path = '/audits/' + audit.id
    void audit
    if (!open) return
    const controller = new AbortController()
    api<AuditReport>(path, undefined, controller.signal).then(found => {
      report = found
      error = ''
      // Opening it takes the green mark away.
      attention.refresh(true)
    }).catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function act(action: 'stop' | 'again') {
    if (busy) return
    busy = true
    error = ''
    try {
      await api('/audits/' + audit.id + '/' + action, {})
      await ws.refresh()
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

<div class="audit">
  <p class="row wrap small">
    <Status state={audit.open ? 'blocked' : auditStates[audit.status]} size="dense" decorative/>
    <span class="line">{auditLine(audit, clock)}</span>
    {#if reported}<button class="link" aria-expanded={open} aria-controls={id} onclick={() => open = !open}>Report</button>{/if}
    {#if audit.can.stop}<button class="link" disabled={busy || ws.stale} onclick={() => act('stop')}>Stop audit</button>{/if}
    {#if audit.can.again}<button class="link" disabled={busy || ws.stale} onclick={() => act('again')}>Try again</button>{/if}
    {#if !audit.release}<span class="small dim at">{clock(audit.at)}</span>{/if}
  </p>
  {#if error}<p class="alert small" role="alert">{error}</p>{/if}
  <div {id} class="report" hidden={!open}>
    {#if open && report}
      {const models = $derived(auditModels(report))}
      <p class="small">{clock(report.at)}{models ? ' · ' + models : ''}</p>
      <p class="small">Read: {auditRead(report)}</p>
      {#each auditSkipped(report) as skipped (skipped)}
        <p class="small dim">Not read: {skipped}</p>
      {/each}
      <p class="small dim">Not covered: pictures in comments, edit history, the wiki, discussions and Actions logs.</p>
      {#each leaks as leak (leak.id)}
        <LeakCard {leak} onchange={saved => report = { ...report!, findings: report!.findings.map(f => f.id === saved.id ? saved : f) }}/>
      {/each}
      {#if harmless.length}
        <h4>Looked at, no leak</h4>
        {#each harmless as leak (leak.id)}<LeakCard {leak}/>{/each}
      {/if}
    {:else if open && !error}<p class="small" role="status">Reading the report…</p>{/if}
  </div>
</div>

<style>
  .audit { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px }
  p { margin: 0; gap: 4px 10px; overflow-wrap: anywhere }
  .at { margin-left: auto }
  .line { color: var(--ink) }
  .report:not([hidden]) { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px; padding-left: 12px; border-left: 2px solid var(--line) }
  h4 { margin: 6px 0 0 }
</style>
