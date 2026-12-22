<script lang="ts">
  import { ProgressLine, Status as StatusMark } from './lib/ui'
  import { type Status, type WorkUnit } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { now } from './clock.svelte'
  import { duration, exceeded, finishWindow, interval, liveWait, modelHistory, phase, remaining, type Timing } from './timing'

  let { timing, status, units, followup = false, stopping = false, waiting = false }: {
    units?: WorkUnit[]
    timing: Timing; status: Status; followup?: boolean; stopping?: boolean; waiting?: boolean
  } = $props()
  let steps = $derived(timing.steps)
  let done = $derived(steps.filter(s => s.state === 'done').length)
  let live = $derived(steps.find(s => s.state === 'active'))
  let stopped = $derived(steps.find(s => s.state === 'stopped'))
  // The line agrees with the row's mark: red where the run stopped, grey where it was cancelled.
  let halt = $derived(status === 'failed' || status === 'blocked' ? 'stopped' : 'cancelled')
  let running = $derived(status === 'running' && !stopping && !timing.interrupted)
  let current = $derived(!ws.stale && (running || status === 'queued' || live) ? now() : null)
  let wait = $derived(liveWait(timing, current))
  let waitMs = $derived((timing.wait_ms ?? 0) + wait.extra)
  let forecast = $derived(timing.refined ?? timing.initial ?? timing.planner)
  let source = $derived(timing.refined ? 'From this step' : timing.initial ? 'History' : 'PLN estimate')
  let description = $derived(steps.map(s => phase(s, units) + ' · ' + s.state).join(', '))
</script>

<div class="progress">
  <div class="row wrap labels">
    <span>{done} of {steps.length} steps</span>
    {#if status === 'queued'}
      {#if timing.held}
        <!-- The card's status line already says why it waits. -->
        <span>Queued{current ? ' · ' + interval(timing.queued_ms, current) + ' waiting' : ''}</span>
      {:else}
        <span>{timing.ahead ?? '—'} ahead{#if current} · {interval(timing.queued_ms, current)} waiting{/if}</span>
      {/if}
    {:else if timing.interrupted}
      <span>Timing interrupted</span>
    {:else if timing.started_ms !== null && (timing.ended_ms !== null || current !== null)}
      <span>{interval(timing.started_ms, timing.ended_ms ?? current, waitMs)} {waitMs || wait.paused ? 'AI time' : timing.ended_ms === null ? 'elapsed' : 'execution'}</span>
      {#if waitMs || wait.paused}<span>{duration(waitMs / 1000)} waiting for answers</span>{/if}
    {:else if !stopping && !ws.stale}
      <span>Time unavailable</span>
    {/if}
  </div>
  <ProgressLine label="Delivery steps" paused={ws.stale || stopping || waiting || wait.paused}
    steps={steps.map(step => ({ state: step.state === 'stopped' ? halt : step.state, title: phase(step, units) + ' · ' + step.state }))}
    text={done + ' of ' + steps.length + ' steps complete. ' + description}/>
  {#if stopped}
    <!-- Where it stopped is a fact. The row's own status says that it stopped. -->
    <span>Stopped at {phase(stopped, units)}</span>
  {/if}
  {#if live?.stage === 'jobs' && current}
    <span>Waiting for jobs · {interval(live.started_ms, current)}</span>
  {:else if running && current}
    {#if forecast}
      <div>
        {#if wait.paused}
          <strong>Estimate paused · {exceeded(forecast, current, wait.extra) ? 'Past estimate' : remaining(forecast, current, wait.extra) + ' AI time left'}</strong>
        {:else if exceeded(forecast, current, wait.extra)}
          <strong><StatusMark state="warning" label={'Past estimate · ' + finishWindow(forecast, current, wait.extra)} size="dense" written/></strong>
        {:else}
          <strong class="accent">{forecast.wait_ms || wait.extra ? 'Adjusted finish' : 'Est. finish'} {finishWindow(forecast, current, wait.extra)}</strong>
        {/if}
        <div>{source}{#if forecast.samples} · {modelHistory(forecast.samples, forecast.mixed_routes)}{/if}</div>
        {const initialMissed = $derived(timing.initial && timing.initial !== forecast && exceeded(timing.initial, current, wait.extra))}
        {const plannerMissed = $derived(timing.planner && timing.planner !== forecast && exceeded(timing.planner, current, wait.extra))}
        {#if initialMissed || plannerMissed}
          <div><StatusMark state="warning" size="dense" written label={initialMissed && plannerMissed ? 'Past initial and PLN estimates' :
            initialMissed ? 'Past initial estimate' : 'Past PLN estimate'}/></div>
        {/if}
      </div>
    {:else if followup}
      <span>Follow-up · No estimate</span>
    {:else if timing.last_seconds !== null}
      <span>Too little history · Last {duration(timing.last_seconds)} · {modelHistory(timing.samples, timing.mixed_routes)}</span>
    {:else}
      <span>No comparable runs yet</span>
    {/if}
  {/if}
</div>

<style>
  .progress { display: grid; gap: 6px; font-size: 12px; color: var(--dim); font-variant-numeric: tabular-nums }
  .labels { justify-content: space-between; gap: 2px 6px; color: var(--soft) }
</style>
