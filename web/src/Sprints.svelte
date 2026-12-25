<script lang="ts">
  import Play from '@lucide/svelte/icons/play'
  import ArrowUpRight from '@lucide/svelte/icons/arrow-up-right'
  import ChartNoAxesColumn from '@lucide/svelte/icons/chart-no-axes-column'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import { active, timestamp, type Run, type Status as RunState } from './api'
  import { activeUnit, canSteer, outcome, changedDev, checkLabel, concluded, prerequisites, matchesWork, workLabel, unitLabel } from './delivery'
  import { featureLabel } from './references'
  import { describeLead } from './models.svelte'
  import { projectQuestions } from './questions.svelte'
  import { workspace as ws } from './workspace.svelte'
  import WorkspacePage from './WorkspacePage.svelte'
  import { sprintStatus, wakeLabel } from './jobs'
  import { phase } from './timing'
  import LaunchForm from './LaunchForm.svelte'
  import { launchKinds } from './launchOptions'
  import RunStatus from './RunStatus.svelte'
  import { Button, Card, Segmented, Status, correction } from './lib/ui'
  import { columnStates, unitRunState } from './statusMap'
  import Cancel from './Cancel.svelte'
  import Hold from './Hold.svelte'
  import LimitPause from './LimitPause.svelte'
  import RouteSwitch from './RouteSwitch.svelte'
  import Progress from './Progress.svelte'
  import PRChip from './PRChip.svelte'
  import MergeChip from './MergeChip.svelte'
  import UnitRuns from './UnitRuns.svelte'
  import { yourMerge } from './merge'
  import SprintMerges from './SprintMerges.svelte'
  import MergeAction from './MergeAction.svelte'
  import { mergeSettings } from './mergeSettings.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import Dialog from './Dialog.svelte'

  let start = $state(false)
  $effect(() => { if (ws.project) mergeSettings.load(ws.project.id) })
  let report = $state(false)
  let timing = $state<{ refresh: () => void }>()
  let query = $state('')
  let filter = $state('')
  const filters = [['', 'All'], ['build', 'Builds'], ['sprint', 'Sprints']]

  function result(item: Run) {
    const latest = item.job_followup ?? item
    const status = sprintStatus(item)
    const step = latest.timing?.steps.find(s => s.state === 'active')
    if (status === 'running') {
      if (latest.cancel_requested) return { status, label: 'Stopping…' }
      if (step?.stage === 'jobs' || !active(latest.status)) return { status, label: 'Waiting for jobs' }
      if (step && !item.delivery) return { status, label: phase(step) }
    }
    return outcome({ status, kind: item.kind, delivery: item.delivery }, changedDev(item, ws.project!))
  }

  let assignments = $derived([...ws.data!.sprints, ...ws.data!.mini_sprints]
    .sort((a,b) => Date.parse(b.created_at) - Date.parse(a.created_at)))
  let sprints = $derived(assignments.filter(s => (!filter || filter === s.kind) &&
    matchesWork(query, s, s.prompt, s.progress, s.workload ?? '', sprintStatus(s), s.dev, result(s).label,
      s.delivery?.rounds.at(-1)?.gaps, s.delivery?.rounds.at(-1)?.evidence,
      s.job_followup?.progress, s.live_message, s.job_followup?.live_message, s.question,
      s.delivery?.units?.map(unit => unitLabel(unit.id, s.delivery?.units)).join(' '))))
  /** Nothing moves until the person merges, answers or goes on with a unit. */
  function waitsForYou(item: Run) {
    if (pullRequests.waits(item)) return true
    const open = active(item.status) ? (item.unit_runs ?? []).filter(u => u.state === 'active' || u.state === 'stopped') : []
    return !!open.length && open.every(u => ['you', 'blocked'].includes(
      unitRunState(u, yourMerge(u.run ? pullRequests.byRun[u.run] : undefined)).state))
  }
  /** What a sprint reports beside what its units say themselves, right below. */
  const beyondUnits = (line: string) =>
    line.split(' · ').filter(part => !/^(\d+ of \d+ units landed|Unit \d+ waits for your answer)$/.test(part)).join(' · ')
  const columns: { title: keyof typeof columnStates; statuses: RunState[] }[] = [
    { title: 'Queued', statuses: ['queued'] },
    { title: 'Running', statuses: ['running'] },
    { title: 'Needs attention', statuses: ['failed', 'blocked', 'cancelled'] },
    { title: 'Finished', statuses: ['complete', 'verified'] },
  ]

  function column(statuses: RunState[]) {
    // Running work that only the person can move on stands where they look for it.
    const place = (s: Run) => { const { status } = result(s); return status === 'running' && !ws.stale && waitsForYou(s) ? 'blocked' : status }
    const list = sprints.filter(s => statuses.includes(place(s)))
    return statuses.includes('queued') ? list.sort((a,b) =>
      ((a.job_followup ?? a).timing?.ahead ?? 0) - ((b.job_followup ?? b).timing?.ahead ?? 0)) : list
  }
</script>

<WorkspacePage title="Sprints" search="Search sprints" bind:query>
  {#snippet actions()}
    <Button round aria-label="Timing" title="Timing" onclick={() => report = true}><ChartNoAxesColumn size={15}/></Button>
    {#if ws.project!.mode !== 'solo'}
      <Button aria-label={launchKinds.sprint.start} title={launchKinds.sprint.start} onclick={() => start = true}><Play size={14}/> <span class="label">{launchKinds.sprint.start}</span></Button>
    {/if}
    <Button variant="primary" onclick={() => ws.askNewChat('PLN')}><MessagesSquare size={15}/> Plan with PLN</Button>
  {/snippet}
  {#if ws.syncMessage}
    <div class="sync-notice row small warn" role="status">
      {ws.syncMessage}<button class="link" onclick={() => ws.refresh()}>Refresh</button>
    </div>
  {/if}
  <div class="page-tools">
    <Segmented label="Filter assignments">
      {#each filters as [kind, label]}
        <button aria-pressed={kind === filter} onclick={() => filter = kind}>{label}</button>
      {/each}
    </Segmented>
  </div>
  {#if !sprints.length}
    <div class="empty" role="status">
      {#if query.trim()}
        No matching sprints.
      {:else}
        <h3>{filter === 'sprint' ? 'No sprints yet' : 'No builds yet'}</h3>
        Plan something new with PLN. DEV builds it and REV reviews it.
        {#if ws.project!.mode === 'solo'}
          Team mode adds full sprints.
          {#if ws.project!.role === 'admin'}<button class="link" onclick={() => ws.navigate({ tab: 'Settings' })}>Project settings</button>{/if}
        {/if}
      {/if}
    </div>
  {:else}
    <div class="board">
      {#each columns as col}
        {const items = $derived(column(col.statuses))}
        <section class={{vacantColumn: !items.length, running: col.title === 'Running'}}>
          <h3 class="row"><Status state={columnStates[col.title]} size="dense" live={false} decorative/>{col.title} <span class="dim mono">{items.length}</span></h3>
          {#each items as item (item.id)}
            {const latest = $derived(item.job_followup ?? item)}
            {const delivery = $derived(item.delivery)}
            {const unit = $derived(activeUnit(delivery))}
            {const round = $derived(delivery?.rounds.at(-1))}
            {const summary = $derived(item.question || latest.input_open && latest.live_message ||
              (latest.status === 'verified' && round?.evidence) ||
              (delivery && ['changes_requested', 'stalled', 'failed'].includes(delivery.stage) && round?.gaps) ||
              (item.unit_runs?.length ? beyondUnits(latest.progress) : latest.progress))}
            {const pending = $derived(item.jobs.filter(j => active(j.state)).length)}
            {const state = $derived(result(item))}
            {const waiting = $derived(ws.questionRun === latest.id)}
            {const asks = $derived(!waiting && active(latest.status) && !!latest.timing?.waiting_at_ms)}
            <Card as="article" class={['assignment', {live: state.status === 'running'}]}
              {@attach correction(delivery?.stage === 'repair' ? delivery.rounds.length : 0)}>
              <button class="card" onclick={() => ws.openThread(item.conversation_id, latest.id)}>
                <div class="row wrap">
                  <strong class="grow">{workLabel(item)}</strong>
                  {#if (item.question || asks) && !waiting && !ws.stale}
                    <Status state="you" label="Question for you" embedded class={'status ' + state.status}/>
                  {:else if waitsForYou(item) && !ws.stale}
                    <Status state="you" label={pullRequests.waits(item) ? 'Ready to merge' : 'Waits for you'} embedded class={'status ' + state.status}/>
                  {:else if item.on_hold && active(item.status) && !latest.cancel_requested && !ws.stale}
                    <Status state="waiting" label="Paused" embedded class={'status ' + state.status}/>
                  {:else}
                    <RunStatus run={latest} {...state} label={unit && !latest.cancel_requested ? 'DEV working' : state.label} embedded/>
                  {/if}
                  <ArrowUpRight size={15} class="dim"/>
                </div>
                {#if item.feature_ref || item.feature_id}<span class="scope">{featureLabel(item.feature_ref)}</span>{/if}
                {#if item.workload || delivery?.units?.length || item.job_followup || delivery?.yolo}
                  <div class="row wrap">
                    {#if delivery?.yolo}<small class="yolo mono" title="Delivers without stopping to ask">YOLO</small>{/if}
                    {#if item.workload}<small class="workload">{item.workload}</small>{/if}
                    {#if delivery?.units?.length}<small>{item.workload ? '· ' : ''}{delivery.units.length} units</small>{/if}
                    {#if item.job_followup}<small>Job follow-up</small>{/if}
                  </div>
                {/if}
                {#if latest.timing && !item.unit_runs}
                  <Progress timing={latest.timing} units={delivery?.units} status={latest.status} followup={!!item.job_followup} {waiting}
                    stopping={latest.cancel_requested}/>
                {/if}
                {#if unit}
                  <div class="unit">
                    <p>{unitLabel(unit.id, delivery?.units)}{unit.kind === 'report' ? ' · Read-only report' : ''}</p>
                    <small>Order {unit.order} of {delivery?.units?.length} · {prerequisites(unit, delivery?.units)}</small>
                  </div>
                {/if}
                {#if summary && summary.toLowerCase() !== latest.status && summary !== state.label}
                  <p class="summary">{summary}</p>
                {/if}
                {#if delivery}
                  {const pln = $derived(delivery.conclusion?.planner ?? delivery.plan?.planner ?? delivery.planner)}
                  {const dev = $derived(describeLead(unit?.developer ?? delivery.repairer ?? round?.developer ?? item))}
                  {const rev = $derived(describeLead(round?.reviewer ?? delivery.reviewer))}
                  <div class="participants">
                    {#if pln}
                      <small class="row"><b class="mono">PLN</b><span class="truncate" title={describeLead(pln)}>{describeLead(pln)}</span></small>
                    {/if}
                    {#if !item.unit_runs}<small class="row"><b class="mono">DEV</b><span class="truncate" title={dev}>{dev}</span></small>{/if}
                    <small class="row"><b class="mono">REV</b><span class="truncate" title={rev}>{rev}</span></small>
                  </div>
                  {#if round && delivery.stage !== 'repair'}
                    <small>Round {delivery.rounds.length} · {checkLabel(round.check, active(item.status))}
                      {#if round.tree} · <span class="mono" title={round.tree}>{round.tree.slice(0,8)}</span>{/if}
                    </small>
                  {/if}
                {/if}
                {#if delivery}<PRChip runId={item.id}/>{/if}
                {#if item.git_handoff}<MergeChip runId={item.id}/>{/if}
                {#if pending}<small class="fact"><Status state="working" size="dense" live={false} decorative/>{pending} background {pending === 1 ? 'job' : 'jobs'} active</small>{/if}
                {#if item.job_wake === 'pending' || item.job_wake === 'skipped'}<small>{wakeLabel[item.job_wake]}</small>{/if}
                {#if changedDev(item, ws.project!)}<small><Status state="warning" label="Dev changed since this run" size="dense" written/></small>{/if}
                {#if item.spec_changed}<small><Status state="warning" label="Spec changed since launch" size="dense" written/></small>{/if}
                {#if item.worktree_may_be_newer}<small><Status state="warning" label="Later edits may have changed the worktree" size="dense" written/></small>{/if}
                <small class="row">
                  {#if !delivery}<span>DEV only</span>{/if}
                  <span class="truncate grow">{item.dev}</span>
                  <time title={timestamp(item.created_at, true)}>{timestamp(item.created_at)}</time>
                </small>
              </button>
              {#if item.unit_runs?.length}<div class="unit-runs-at"><UnitRuns run={item}/></div>{/if}
              {#if delivery?.stage === 'limited' && delivery.paused && item.status === 'blocked'}
                <div class="pause"><LimitPause run={item.id} pause={delivery.paused} compact/></div>
              {/if}
              <footer class="row wrap">
                <button class="link" onclick={() => ws.openThread(item.conversation_id, latest.id)}>Review run</button>
                {#if item.git_handoff || delivery?.stage === 'merging'}<MergeAction runId={item.id} compact/>{/if}
                {#if mergeSettings.github && delivery && item.kind === 'sprint' && (active(item.status) || pullRequests.byRun[item.id]?.state === 'open')}
                  <SprintMerges run={item.id} merging={delivery.stage === 'merging'}/>
                {/if}
                {#if delivery && !delivery.bot_pr && !item.job_followup && (active(item.status) || delivery.stage === 'limited')}
                  <RouteSwitch run={item.id} {delivery}/>
                {/if}
                {#if delivery && !delivery.bot_pr && active(item.status)}<Hold run={item}/>{/if}
                {#if asks}
                  <button class="link" onclick={() => { projectQuestions.showChat(item.conversation_id); ws.openThread(item.conversation_id) }}>Answer in chat</button>
                {:else if waiting}
                  <button class="link" onclick={() => ws.openThread(item.conversation_id)}>Answer in chat</button>
                {:else if canSteer(latest)}
                  <button class="link" disabled={ws.stale} onclick={() => ws.openThread(item.conversation_id)}>Steer DEV</button>
                {:else if item.question && delivery?.stage !== 'escalated' && delivery?.stage !== 'limited'}
                  <button class="link" onclick={() => ws.openThread(item.conversation_id)}>Reply in chat</button>
                {:else if pending || item.job_wake === 'pending'}
                  <button class="link" onclick={() => ws.openThread(item.conversation_id)}>View jobs</button>
                {:else if concluded(item)}
                  <a class="link" href={'/api/runs/' + item.id + '/report'} target="_blank" rel="noreferrer">Open report</a>
                {:else}
                  <button class="link" onclick={() => ws.openThread(item.conversation_id)}>Chat</button>
                {/if}
                {#if active(latest.status)}<span class="grow"></span><Cancel run={latest}/>{/if}
              </footer>
            </Card>
          {:else}
            <div class="vacant">No sprints</div>
          {/each}
        </section>
      {/each}
    </div>
    {#if ws.data!.sprints.length >= 50 || ws.data!.mini_sprints.length >= 50}
      <small class="dim">Up to 50 per kind · Active and blocked work first</small>
    {/if}
  {/if}
</WorkspacePage>

{#if start}
  <LaunchForm close={() => start = false} submitted={() => { query = ''; filter = '' }}/>
{/if}
{#if report}
  <Dialog title="Timing" close={() => report = false} large>
    {#snippet actions()}
      {#if timing}
        <button class="link" onclick={timing.refresh}><RefreshCw size={14}/> Refresh</button>
      {/if}
    {/snippet}
    {#await import('./TimingReport.svelte')}
      <p class="empty" role="status">Opening timing…</p>
    {:then panel}
      <panel.default bind:this={timing} initial={filter}/>
    {:catch}
      <p class="empty" role="alert">Couldn’t open timing. Reload the page to try again.</p>
    {/await}
  </Dialog>
{/if}

<style>
  .page-tools { margin-bottom: 10px }
  .board { display: grid; gap: var(--section-gap); grid-template-columns: repeat(4,minmax(0,1fr)) }
  section h3 { font-size: 13px; padding: 10px 4px; border-bottom: 1px solid var(--line); margin-bottom: 12px }
  section h3 span { margin-left: auto; font-size: 12px }
  :global(.surface.assignment) { margin-bottom: 12px; border-radius: 10px }
  :global(.surface.assignment.live) { border-color: var(--blue-edge) }
  :global(.surface.assignment:hover) { border-color: var(--accent) }
  .card { padding: 14px; text-align: left; width: 100%; display: grid; grid-template-columns: minmax(0,1fr); gap: 9px; overflow-wrap: anywhere }
  .scope { font-size: 12.5px; color: var(--soft) }
  .workload { text-transform: capitalize }
  small.yolo { border: 1px solid var(--line); border-radius: 4px; padding: 0 5px; font-size: 10.5px; letter-spacing: .06em; color: var(--accent) }
  .summary { display: -webkit-box; line-clamp: 3; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden }
  .card strong { font-size: 14px; line-height: 1.4 }
  .card p, small { color: var(--dim); font-size: 12px }
  .unit { border-left: 2px solid var(--blue-edge); padding-left: 9px }
  .unit p { color: var(--ink); font-weight: 500 }
  small { font-size: 11.5px }
  .participants { display: grid; gap: 3px }
  .participants b { font-size: 11px; color: var(--soft) }
  footer .link { min-height: 28px; display: inline-flex; align-items: center }
  footer { margin: 0 14px; padding: 8px 0; border-top: 1px solid var(--line); gap: 4px 12px }
  .pause { margin: 0 14px 6px }
  .unit-runs-at { margin: 0 14px 12px }
  .vacant { text-align: center; padding: 32px 0; border: 1px dashed var(--line); border-radius: 9px; color: var(--faint); font-size: 12px }
  @media (max-width: 1030px) { .board { grid-template-columns: repeat(2,minmax(0,1fr)) } }
  @media (max-width: 600px) {
    .board { grid-template-columns: minmax(0,1fr) }
    .vacantColumn { display: none }
    .page-tools :global(.segments) { width: 100% }
    .page-tools :global(.segments button) { flex: 1 1 auto; min-height: 32px }
    .running { order: -1 }
    footer .link { min-height: 36px }
  }
  /* The button keeps its name for a screen reader. */
  @media (max-width: 460px) { .label { display: none } }
</style>
