<script lang="ts">
  import { Button, Card, Segmented, Status } from './lib/ui'
  import { forecastStates } from './statusMap'
  import { untrack } from 'svelte'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import Copy from '@lucide/svelte/icons/copy'
  import Download from '@lucide/svelte/icons/download'
  import { downloadText } from './download'
  import { api, message } from './api'
  import { workLabel } from './delivery'
  import { featureLabel } from './references'
  import { workloads } from './models.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { duration, estimate, medianExecution, modelHistory, tally, typicalFinish, type TimedRun } from './timing'
  import { filterTiming, timingCSV, workloadKey } from './timingReport'

  let { initial }: { initial: string } = $props()
  let filter = $state(untrack(() => initial))
  let workload = $state('')
  const project = untrack(() => ws.project!.id)
  let runs = $state.raw<TimedRun[]>()
  let error = $state('')
  let revision = $state(0)
  let visible = $derived(filterTiming(runs ?? [], filter, workload))
  let typical = $derived(medianExecution(visible))
  let sprints = $derived(visible.filter(r => r.kind === 'sprint'))
  let feedback = $state.raw<{ rows: TimedRun[]; manual: boolean }>()
  const presets = { ...workloads, other: 'Other' }
  const sources = ['initial', 'planner'] as const
  const names = { initial: 'History · From start', planner: 'PLN · After planning' }
  const labels = { early: 'Early', within: 'In range', late: 'Late' }

  export function refresh() {
    revision++
  }

  $effect(() => {
    revision
    const request = new AbortController()
    const signal = AbortSignal.any([request.signal, AbortSignal.timeout(15000)])
    error = ''
    runs = undefined
    feedback = undefined
    api<{ runs: TimedRun[] }>('/projects/' + project + '/timing', undefined, signal)
      .then(data => { if (!request.signal.aborted) runs = data.runs })
      .catch(e => { if (!request.signal.aborted) error = message(e) })
    return () => request.abort()
  })

  function download() {
    downloadText('subfloor-timing.csv', timingCSV(visible), 'text/csv')
  }

  async function copy() {
    const rows = visible
    try {
      await navigator.clipboard.writeText(timingCSV(rows))
      feedback = { rows, manual: false }
    } catch {
      feedback = { rows, manual: true }
    }
  }
</script>

<div class="report">
  <div class="page-tools">
    <Segmented label="Filter timing">
      {#each [['', 'All'], ['build', 'Mini-sprints'], ['sprint', 'Sprints']] as [kind, label]}
        <button aria-pressed={kind === filter} onclick={() => filter = kind}>{label}</button>
      {/each}
    </Segmented>
    <select class="control" aria-label="Workload" bind:value={workload}>
      <option value="">All workloads</option>
      {#each Object.entries(presets) as [key, label]}
        <option value={key}>{label}</option>
      {/each}
    </select>
    <div class="exports row">
      <Button disabled={!visible.length} onclick={copy}><Copy size={14}/> Copy CSV</Button>
      <Button data-blob-download="csv" disabled={!visible.length} onclick={download}><Download size={14}/> Download CSV</Button>
    </div>
  </div>
  <p class="scope row wrap">
    {#if typical !== null}
      <strong aria-live="polite">Median AI execution · {duration(typical)} across {visible.length} {visible.length === 1 ? 'run' : 'runs'}</strong>
    {/if}
    <span class="dim">Your last 50 successful runs per kind.</span>
  </p>
  {#if feedback?.rows === visible}
    {#if feedback.manual}
      <p role="status">Clipboard unavailable. Select the CSV below to copy it manually.</p>
      <textarea readonly aria-label="CSV for manual copy" rows="3" onfocus={e => e.currentTarget.select()} value={timingCSV(visible)}></textarea>
    {:else}
      <p role="status" class="good">Copied CSV for {visible.length} {visible.length === 1 ? 'run' : 'runs'}.</p>
    {/if}
  {/if}
  {#if error}
    <p class="alert" role="alert">{error}</p>
  {:else if !runs}
    <p role="status">Loading timing…</p>
  {:else if !runs.length}
    <p class="empty">No measured runs yet.</p>
  {:else if !visible.length}
    <div class="empty">
      <p role="status">No runs match these filters.</p>
      <Button onclick={() => { filter = ''; workload = '' }}>Clear filters</Button>
    </div>
  {:else}
    <div class="totals">
      {#each sources as source}
        {#if source === 'initial' || sprints.length > 0}
          {const summary = $derived(tally(source === 'initial' ? visible : sprints, source))}
          <Card as="section" class="total" aria-label={names[source]}>
            <h3>{names[source]}</h3>
            {#if summary.miss !== null}
              <p class="row wrap"><strong>{Math.round(summary.within * 100 / summary.total)}% in range</strong>
                <span>Typical miss · {duration(summary.miss)}</span>
                <span class="dim">{summary.total} of {source === 'initial' ? visible.length + ' runs' : sprints.length + ' sprints'} estimated</span>
              </p>
              <div class="distribution" aria-hidden="true">
                <i style:flex={summary.early}></i><i style:flex={summary.within}></i><i style:flex={summary.late}></i>
              </div>
              <p class="row wrap key"><span><i></i>{summary.early} early</span>
                <span><i></i>{summary.within} in range</span><span><i></i>{summary.late} late</span></p>
              {#if summary.bias !== null}<p>{typicalFinish(summary.bias)}</p>{/if}
            {:else}
              <p class="dim">No estimates to compare yet.</p>
            {/if}
          </Card>
        {/if}
      {/each}
    </div>
    <h3>Estimate vs actual · {visible.length} {visible.length === 1 ? 'run' : 'runs'}</h3>
    <Card class={['runs', {mini: !sprints.length}]}>
      {#each visible as run (run.id)}
        <button onclick={() => ws.openThread(run.conversation_id, run.id)}>
          <span class="title">
            <strong>{workLabel(run)}</strong>
            {#if run.feature_ref}<span>{featureLabel(run.feature_ref)}</span>{/if}
            <span class="dim">{presets[workloadKey(run.workload)]}
              · {new Date(run.ended_ms).toLocaleDateString()} · {duration(run.seconds)} {run.wait_ms ? 'AI time' : 'total'}</span>
            {#if run.wait_ms}<span class="dim">{duration(run.wait_ms / 1000)} waiting for answers</span>{/if}
          </span>
          {#each sources as source}
            {#if source === 'initial' || sprints.length > 0}
              {const forecast = $derived(run[source])}
              <span class="comparison">
                {#if forecast && forecast.result && forecast.actual_seconds !== null}
                  <span class="dim">{source === 'initial' ? 'History · ' + modelHistory(forecast.samples, forecast.mixed_routes) : names.planner}</span>
                  <span>{estimate(forecast)} → {duration(forecast.actual_seconds)}
                    <b><Status state={forecastStates[forecast.result]} label={labels[forecast.result]} size="dense" written/></b>
                  </span>
                {:else if source === 'initial' || run.kind === 'sprint'}
                  <span class="dim">No {source === 'initial' ? 'historical' : 'PLN'} estimate</span>
                {/if}
              </span>
            {/if}
          {/each}
          <ArrowUpRight size={16} class="accent"/>
        </button>
      {/each}
    </Card>
  {/if}
</div>

<style>
  .report { padding: var(--gutter); font-size: 13px; overflow-wrap: anywhere; font-variant-numeric: tabular-nums }
  .page-tools { margin-bottom: 10px; gap: 10px }
  select { width: 170px; background: var(--bg) }
  .exports { margin-left: auto }
  .scope, .report > [role=status], textarea { margin-bottom: var(--section-gap) }
  .scope { gap: 4px 16px }
  textarea { font: 12px/1.5 var(--mono); white-space: pre }
  .totals { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: var(--section-gap); margin-bottom: var(--section-gap) }
  :global(.surface.total) { display: grid; gap: 10px; padding: var(--panel-padding); align-content: start }
  :global(.surface.total) strong { font-size: 19px; letter-spacing: -.025em }
  :global(.surface.total) p { gap: 6px 16px }
  .distribution { display: flex; border-radius: 4px; height: 7px; overflow: hidden }
  /* The bar and its key share three colours: early, in range, late. The key's words stay untinted. */
  .distribution i, .key i { background: var(--accent) }
  .distribution i + i, .key span + span i { background: var(--green) }
  .distribution i:last-child, .key span:last-child i { background: var(--amber) }
  .key i { display: inline-block; width: 8px; height: 8px; border-radius: 2px; margin-right: 6px }
  :global(.surface.runs) { margin-top: 10px }
  :global(.surface.runs) button { display: grid; grid-template-columns: minmax(0,1.3fr) repeat(2, minmax(0,1fr)) auto; width: 100%; text-align: left; padding: 14px; gap: 12px }
  :global(.surface.runs.mini) button { grid-template-columns: minmax(0,1.3fr) minmax(0,1fr) auto }
  :global(.surface.runs) button:hover { background: var(--hover) }
  :global(.surface.runs) button + button { border-top: 1px solid var(--line) }
  .title, .comparison { display: grid; grid-template-columns: minmax(0,1fr); gap: 4px }
  :global(.surface.runs) .dim { font-size: 12px }
  b { margin-left: 6px }
  @media (max-width: 760px) {
    select { flex: 1 1 150px }
    .page-tools :global(.segments) { flex: 1 1 auto }
    .page-tools :global(.segments button) { flex: 1 1 auto; padding-inline: 8px }
    .exports { width: 100% }
    .exports :global(.btn) { flex: 1 1 auto }
    .totals { display: flex; flex-direction: column }
    :global(.surface.total) { gap: 6px }
    :global(.surface.runs) button, :global(.surface.runs.mini) button { grid-template-columns: minmax(0,1fr) auto; gap: 8px }
    .comparison { grid-column: 1 / -1; gap: 2px }
    .comparison:empty { display: none }
    :global(.surface.runs svg) { grid-row: 1; grid-column: 2 }
  }
</style>
