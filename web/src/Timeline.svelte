<script lang="ts">
  import { Card, Status } from './lib/ui'
  import { forecastStates } from './statusMap'
  import { untrack } from 'svelte'
  import { active, type Run } from './api'
  import { now } from './clock.svelte'
  import { prerequisites, stepLead } from './delivery'
  import { describeLead } from './models.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { duration, estimate, exceeded, interval, liveWait, modelHistory, originalWindow, phase, stepTime, type Timing } from './timing'
  import Progress from './Progress.svelte'

  let { run, timing, inspect }: { run: Run; timing: Timing; inspect: (id: number) => void } = $props()
  let live = $derived(timing.steps.find(s => s.state === 'active'))
  let activeRun = $derived(active(run.status) || !!live)
  let expanded = $state(untrack(() => activeRun))
  let current = $derived(activeRun && !ws.stale && expanded ? now() : null)
  let wait = $derived(liveWait(timing, current))
  let queueEnd = $derived(timing.started_ms ?? (run.status === 'queued' ? current : null))
  let done = $derived(timing.steps.filter(s => s.state === 'done').length)
  const names = { initial: 'History · From start', planner: 'PLN · After planning', refined: 'History · From this step' }
  const sources = ['initial', 'planner', 'refined'] as const
  const labels = { early: 'Early', within: 'In range', late: 'Late' }
</script>

<Card as="details" class="timeline" open={expanded} ontoggle={event => expanded = (event.currentTarget as HTMLDetailsElement).open}>
  <summary>
    <strong>Timeline</strong>
    <span class="dim">
      · {live ? phase(live, run.delivery?.units) : run.status === 'queued' ? timing.held ?? 'Queued' : done + ' of ' + timing.steps.length + ' steps'}
      {#if run.delivery?.units?.length} · {run.delivery.units.length} work units{/if}
      {#if timing.started_ms !== null && timing.ended_ms !== null && !timing.interrupted}
        · {interval(timing.started_ms, timing.ended_ms, timing.wait_ms)} {timing.wait_ms ? 'AI time' : 'execution'}
        {#if timing.wait_ms} · {duration(timing.wait_ms / 1000)} waiting for answers{/if}
      {/if}
    </span>
  </summary>
  {#if expanded}
    <Progress {timing} units={run.delivery?.units} status={run.status} followup={!!run.job_parent} stopping={run.cancel_requested}
      waiting={ws.questionRun === run.id}/>
    <div class="history">
      <ol aria-label="Delivery timeline">
        <li class={{ active: run.status === 'queued', done: timing.started_ms !== null }}>
          <time title={new Date(timing.queued_ms).toLocaleString()}>{stepTime(timing.queued_ms, timing.queued_ms)}</time>
          <span>Queue</span>
          <span>{interval(timing.queued_ms, queueEnd)}</span>
        </li>
        {#each timing.steps as step}
          {const unit = $derived(step.unit && run.delivery?.units?.find(u => u.id === step.unit))}
          {const waitMs = $derived((step.wait_ms ?? 0) + (step.state === 'active' ? wait.extra : 0))}
          <li class={step.state === 'stopped' && run.status !== 'failed' && run.status !== 'blocked' ? 'cancelled' : step.state}>
            {#if step.started_ms !== null}
              <time title={new Date(step.started_ms).toLocaleString()}>{stepTime(step.started_ms, timing.queued_ms)}</time>
            {:else}
              <time>—</time>
            {/if}
            {const label = $derived(phase(step, run.delivery?.units) + (step.state === 'active' ? ' · Active'
              : step.state === 'stopped' ? ' · Stopped' : step.state === 'paused' ? ' · Paused' : ''))}
            {const ran = $derived(step.state !== 'pending' && step.state !== 'skipped' ? stepLead(step, run.delivery) : undefined)}
            {#if unit}
              <button onclick={() => inspect(unit.id)} aria-haspopup="dialog">
                <span class="title">{label}</span>
                {#if unit.requires.length}<span class="dim">{prerequisites(unit, run.delivery?.units)}</span>{/if}
                {#if ran}<span class="dim model">{describeLead(ran.lead)}{#if ran.why} · <b>{ran.why}</b>{/if}</span>{/if}
              </button>
            {:else}
              <span class="step">{label}
                {#if ran}<span class="dim model">{describeLead(ran.lead)}{#if ran.why} · <b>{ran.why}</b>{/if}</span>{/if}
              </span>
            {/if}
            <span>{step.state === 'skipped' ? 'Skipped' : step.state === 'pending' ? (activeRun ? 'Pending' : '—') : interval(step.started_ms, step.ended_ms ?? (step.state === 'active' ? current : null), waitMs)}
              {#if waitMs}<br/><span class="dim">+ {duration(waitMs / 1000)} wait</span>{/if}
            </span>
          </li>
        {/each}
      </ol>
      <div class="forecasts">
        <h4>AI execution time</h4>
        {#each sources as source}
          {const forecast = $derived(timing[source])}
          {#if forecast}
            <div class="forecast">
              <strong>{names[source]}</strong>
              <span>{estimate(forecast)} estimated</span>
              {#if forecast.result && forecast.actual_seconds !== null}
                <span>{duration(forecast.actual_seconds)} actual · <b><Status state={forecastStates[forecast.result]} label={labels[forecast.result]} size="dense" written/></b></span>
              {:else if run.status === 'running' && current && !run.cancel_requested && !timing.interrupted}
                {#if exceeded(forecast, current, wait.extra)}<Status state="warning" label="Past estimate" size="dense" written/>{/if}
              {/if}
              {#if forecast.wait_ms || wait.paused || wait.extra}
                <span>Original finish {originalWindow(forecast, current ?? forecast.at_ms)} · {duration(((forecast.wait_ms ?? 0) + wait.extra) / 1000)} wait</span>
              {/if}
              {#if forecast.samples}<small class="dim">{modelHistory(forecast.samples, forecast.mixed_routes)}</small>{/if}
            </div>
          {/if}
        {/each}
        {#if !timing.initial && !timing.planner}
          <p class="dim">{run.status === 'queued' ? 'Estimates start at dispatch.' : 'No initial estimate.'}</p>
        {/if}
        <p class="dim">{timing.wait_ms || wait.paused ? 'AI time excludes queue, background and answer waits.' : 'Execution excludes queue and background waits.'}</p>
        {#if run.job_followup || run.job_parent}
          <button class="link" onclick={() => ws.openThread(run.conversation_id, run.job_followup?.id ?? run.job_parent!)}>
            {run.job_parent ? 'Original assignment' : 'Review job follow-up'}
          </button>
        {/if}
      </div>
    </div>
  {/if}
</Card>

<style>
  :global(.surface.timeline) { padding: 0 16px; margin-bottom: 14px; font-size: 13px; overflow-wrap: anywhere; font-variant-numeric: tabular-nums }
  summary { cursor: pointer; padding: 12px 0 }
  .history { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(100%, 300px),1fr)); gap: var(--section-gap); padding: 14px 0; align-items: start }
  ol { padding: 0; list-style: none }
  li { display: grid; grid-template-columns: 8px 84px 1fr auto; align-items: center; gap: 8px; padding: 6px 0; font-size: 12px }
  li + li { border-top: 1px solid var(--line) }
  li::before { content: ''; width: 7px; height: 7px; border: 1px solid var(--edge); border-radius: 50% }
  li.done::before { background: var(--accent) }
  /* The step a run halted on: the row's own colours, on the dot only. Red where work stopped, grey where it was cancelled. */
  li.stopped::before { background: var(--danger); border-color: var(--danger) }
  li.cancelled::before { background: var(--settled); border-color: var(--settled) }
  li.active { color: var(--accent); font-weight: 600 }
  li.active::before { border-color: var(--accent); box-shadow: 0 0 0 3px var(--selection) }
  /* Paused at a usage limit: waiting on the operator, not stopped. */
  li.paused::before { background: var(--amber-fill); border-color: var(--amber-rim) }
  .step { display: grid }
  .model { display: block; font-size: 11.5px; font-weight: 400 }
  .model b { font-weight: 600 }
  time { color: var(--dim); font-size: 11.5px }
  li.pending, li.skipped { color: var(--dim) }
  li button { display: grid; justify-content: stretch; gap: 1px; text-align: left; font-weight: inherit }
  li button .title { color: var(--soft); font-weight: 400; text-decoration: underline; text-decoration-color: var(--edge); text-underline-offset: 3px }
  li button:hover .title { color: var(--accent); text-decoration-color: currentColor }
  .forecasts { border-radius: 8px; background: var(--bg); padding: 14px; display: grid; gap: 10px; font-size: 12px }
  .forecast { display: grid; gap: 2px; border-top: 1px solid var(--line); padding-top: 8px; color: var(--soft) }
  .forecast strong { color: var(--ink) }
  .forecasts .link { justify-self: start }
  @media (max-width: 460px) {
    :global(.surface.timeline) { padding-inline: 12px }
    li { gap: 6px }
  }
</style>
