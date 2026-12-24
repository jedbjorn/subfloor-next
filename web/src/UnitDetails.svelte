<script lang="ts">
  import { active, type Run, type WorkUnit } from './api'
  import { prerequisites, unitLabel, unitState, workLabel } from './delivery'
  import { describeLead } from './models.svelte'

  let { run, unit }: { run: Run; unit: WorkUnit } = $props()
  let report = $derived(unit.kind === 'report')
  let state = $derived(unitState(unit, active(run.status)))
</script>

<div class="details">
  <div>
    <p class="dim small">{workLabel(run)}</p>
    <h3>{unitLabel(unit.id, run.delivery?.units)}</h3>
    <p class="dim small">{state} · Order {unit.order} of {run.delivery?.units?.length} · {prerequisites(unit, run.delivery?.units)}</p>
  </div>
  {#if unit.task}
    <div>
      <h4>PLN assignment</h4>
      <p>{unit.task}</p>
      {#if unit.verify}<p class="dim small">Verified by · {unit.verify}</p>{/if}
    </div>
  {/if}
  {#if unit.summary}
    <div>
      <h4>{report ? 'DEV report' : 'DEV summary'}</h4>
      <p>{unit.summary}</p>
    </div>
  {/if}
  {#each run.inputs.filter(i => i.unit === unit.id && i.status === 'accepted') as item}
    <div>
      <h4>Accepted update</h4>
      <p>{item.body}</p>
    </div>
  {/each}
  {#if unit.developer || unit.started_ms || unit.before}
    <div class="receipt small">
      {#if unit.developer}
        <strong>DEV · {describeLead(unit.developer)}</strong>
        {#if unit.route_reason}<p>{unit.route_reason}</p>{/if}
        {#if unit.resumed}<p>Native session resumed</p>{/if}
      {/if}
      {#if unit.started_ms}<p>Started · {new Date(unit.started_ms).toLocaleString()}</p>{/if}
      {#if unit.ended_ms}<p>Ended · {new Date(unit.ended_ms).toLocaleString()}</p>{/if}
      {#if unit.before}<p>Tree before · <code>{unit.before}</code></p>{/if}
      {#if unit.after}<p>Tree after · <code>{unit.after}</code></p>{/if}
    </div>
  {/if}
</div>

<style>
  .details { display: grid; grid-template-columns: minmax(0,1fr); gap: 16px; overflow-wrap: anywhere; color: var(--soft); font-size: 13px }
  h3, h4 { color: var(--ink); margin-bottom: 4px }
  p { white-space: pre-wrap }
  .receipt { background: var(--canvas); border-radius: 8px; padding: 12px; line-height: 1.7 }
  code { font-size: 11px }
</style>
