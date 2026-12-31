<script lang="ts">
  import { pauseLine } from './resume'
  import { active, type Run } from './api'
  import { boardTitle } from './delivery'
  import { yourMerge } from './merge'
  import { describeLead } from './models.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import { projectQuestions } from './questions.svelte'
  import { unitRunState } from './statusMap'
  import { workspace as ws } from './workspace.svelte'
  import { ProgressLine, RoleCode, Status } from './lib/ui'
  import MergeAction from './MergeAction.svelte'
  import MergeChip from './MergeChip.svelte'
  import PRChip from './PRChip.svelte'
  import SkipUnit from './SkipUnit.svelte'

  // The units of a sprint side by side: who builds each, where it is and what it waits for. An
  // approved unit lands on the sprint branch; in a sprint from before it, each has its own pull
  // request, and a merge that only the person can allow is right here.
  let { run }: { run: Run } = $props()
  let units = $derived(run.unit_runs ?? [])
  let done = $derived(units.filter(u => u.state === 'done' && !u.left_out).length)
  let branch = $derived(run.delivery?.flow === 2)
  let building = $derived(branch && !!run.delivery?.parallel && (active(run.status) || run.status === 'blocked'))
</script>

<div class="unit-runs">
  <ProgressLine label="Units" steps={units.map(u => ({ state: u.state, title: 'Unit ' + u.unit + ' · ' + boardTitle(u.title) }))}
    text={done + ' of ' + units.length + ' units ' + (branch ? 'landed' : 'done')}/>
  <ul>
    {#each units as unit (unit.unit)}
      {const merge = $derived(unit.run ? pullRequests.byRun[unit.run]?.merge : undefined)}
      {const now = $derived(unitRunState(unit, unit.status === 'verified' && yourMerge(unit.run ? pullRequests.byRun[unit.run] : undefined)))}
      <li data-unit={unit.unit} class={{ quiet: unit.state === 'done' }}>
        <div class="row name">
          <Status state={now.state} label={now.label} size="dense" decorative={!unit.question} live={unit.status === 'running'}/>
          {#if unit.conversation_id && unit.run}
            <button class="link grow" onclick={() => ws.openThread(unit.conversation_id!, unit.run!)}>Unit {unit.unit} · {boardTitle(unit.title)}</button>
          {:else}
            <strong class="grow">Unit {unit.unit} · {boardTitle(unit.title)}</strong>
          {/if}
        </div>
        {#if unit.seat || !unit.question}
          <small class="row wrap">
            {#if unit.seat}<RoleCode code={unit.seat + (unit.lane ? ' ' + unit.lane : '')} live/>{/if}
            {#if !unit.question}<span>{now.label}</span>{/if}
          </small>
        {/if}
        {#if unit.lead && unit.state !== 'pending'}
          <small class="truncate" title={describeLead(unit.lead)}>{describeLead(unit.lead)}</small>
        {/if}
        {#if unit.run}<PRChip runId={unit.run}/>{/if}
        {#if merge?.grant && unit.run && unit.state !== 'done'}<MergeChip runId={unit.run}/>
        {:else if unit.waits && !unit.question}<small class="waits">{boardTitle(unit.waits)}</small>{/if}
        {#if unit.question}<p class="small">{boardTitle(pauseLine(unit.question, unit))}</p>{/if}
        {#if unit.run && unit.status === 'verified'}<MergeAction runId={unit.run} compact/>{/if}
        <div class="row wrap ways">
          {#if unit.question && unit.conversation_id}
            <button class="link" onclick={() => { projectQuestions.showChat(unit.conversation_id!); ws.openThread(unit.conversation_id!) }}>Answer</button>
          {/if}
          {#if building && (unit.state === 'stopped' || unit.status === 'blocked')}<SkipUnit run={run.id} unit={unit.unit}/>{/if}
        </div>
      </li>
    {/each}
  </ul>
</div>

<style>
  .unit-runs { display: grid; gap: 8px; min-width: 0 }
  ul { display: grid; gap: 8px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 210px), 1fr)); list-style: none; margin: 0; padding: 0 }
  li { display: grid; grid-template-columns: minmax(0, 1fr); align-content: start; gap: 5px; min-width: 0; padding: 9px 11px;
    background: var(--canvas); border-radius: 8px; overflow-wrap: anywhere }
  .name { display: grid; grid-template-columns: auto minmax(0, 1fr); align-items: start; gap: 7px }
  .name > :global(:first-child) { align-self: start; margin-top: 1px }
  .name strong, .name .link { display: block; width: 100%; overflow-wrap: anywhere; font-size: 13px; font-weight: 600; line-height: 1.35; text-align: left; white-space: normal; color: var(--ink); min-width: 0 }
  .name .link:hover { color: var(--accent) }
  .quiet .link, .quiet strong { font-weight: 500; color: var(--soft) }
  small, p { font-size: 11.5px; color: var(--dim) }
  .waits, p { color: var(--ink) }
  .ways { gap: 4px 14px }
  .ways:empty { display: none }
  @media (max-width: 600px) { .name .link, .ways .link { min-height: 36px } }
</style>
