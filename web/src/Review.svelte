<script lang="ts">
  import { pauseLine } from './resume'
  import Download from '@lucide/svelte/icons/download'
  import GitBranch from '@lucide/svelte/icons/git-branch'
  import { active, timestamp, type Run } from './api'
  import { parseDiff } from './diff'
  import { workspace as ws } from './workspace.svelte'
  import RunStatus from './RunStatus.svelte'
  import DeliveryReview from './DeliveryReview.svelte'
  import CheckReceipts from './CheckReceipts.svelte'
  import HelperReceipt from './HelperReceipt.svelte'
  import Timeline from './Timeline.svelte'
  import Dialog from './Dialog.svelte'
  import HistoryAction from './HistoryAction.svelte'
  import SprintMerges from './SprintMerges.svelte'
  import { mergeSettings } from './mergeSettings.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import Hold from './Hold.svelte'
  import Leftovers from './Leftovers.svelte'
  import { changedDev, outcome, workLabel } from './delivery'
  import { featureLabel } from './references'
  import { openFeature } from './planView'
  import Escalation from './Escalation.svelte'
  import OverReserve from './OverReserve.svelte'
  import LimitPause from './LimitPause.svelte'
  import RouteSwitch from './RouteSwitch.svelte'
  import PRChip from './PRChip.svelte'
  import MergeChip from './MergeChip.svelte'
  import MergeAction from './MergeAction.svelte'
  import { Button, Card, Picker } from './lib/ui'
  let { run, runs }: { run: Run; runs: Run[] } = $props()
  $effect(() => { if (ws.project && run.delivery) mergeSettings.load(ws.project.id) })
  let files = $derived(parseDiff(run.diff))
  let approved = $derived(run.git_handoff && run.delivery?.rounds.at(-1))
  let canCheck = $derived(run.kind === 'build' || run.delivery?.stage === 'concluded')
  let linked = $derived(canCheck && ws.route.review === run.id && ws.route.integration === '1')
  let handoff = $state<string>()
  function closeHandoff() {
    handoff = undefined
    if (linked) ws.closeIntegration()
  }
  let selected = $state<{ run: string; id: number }>()
  let unit = $derived(selected?.run === run.id && run.delivery?.units?.find(unit => unit.id === selected?.id))
  function inspect(id: number) { selected = { run: run.id, id } }
  function runLabel(item: Run) {
    return workLabel(item) + (item.job_parent ? ' · Job follow-up' : '') + ' · ' + timestamp(item.created_at)
  }
</script>

<div class="review">
  <div class={['row wrap', { transfer: approved }]}>
    <div class="grow picker">
      <Picker wrap label="Select run" selected={runLabel(run)} bind:value={() => run.id, review => ws.navigate({ review })}>
        {#each [...runs].reverse() as option}
          <option value={option.id}>{runLabel(option)}</option>
        {/each}
      </Picker>
    </div>
    {#if run.diff}
      <Button href={'/api/runs/' + run.id + '/patch'} download><Download size={14}/> Download patch</Button>
    {/if}
    {#if run.delivery}<PRChip runId={run.id}/>{/if}
    {#if approved || run.delivery?.stage === 'merging'}
      <MergeChip runId={run.id}/>
      <MergeAction runId={run.id} compact/>
    {/if}
    {#if approved}
      <Button aria-haspopup="dialog" onclick={() => handoff = run.id}><GitBranch size={14}/> Git handoff</Button>
    {/if}
  </div>
  {#if run.board}
    <div class="row wrap small">
      {#if run.board.history}<span class="dim">Finished history</span>{/if}
      {#if run.board.replaced_by}
        {const next = $derived(run.board.replaced_by)}
        <button class="link" onclick={() => ws.openThread(next.conversation_id, next.id)}>Replaced by Sprint #{next.number}</button>
      {/if}
      <HistoryAction board={run.board}/>
    </div>
  {/if}
  {#if run.delivery && !run.delivery.bot_pr}
    <div class="row wrap small controls">
      {#if mergeSettings.github && (run.kind === 'sprint' || run.delivery.agreed) && (active(run.status) || pullRequests.byRun[run.id]?.state === 'open')}
        {#key run.id}<SprintMerges run={run.id} merging={run.delivery.stage === 'merging'}/>{/key}
      {/if}
      {#if active(run.status) && !run.cancel_requested && !run.work_ref?.unit}
        {#if run.on_hold}<span class="dim">Work paused</span>{/if}
        {#key run.id}<Hold {run}/>{/key}
      {/if}
    </div>
  {/if}
  {#if run.leftovers}<Leftovers run={run.id} leftovers={run.leftovers}/>{/if}
  {#if run.feature_ref || run.feature_id}
    <div class="scope">
      {#if run.feature_id && ws.plan.features.some(f => f.id === run.feature_id)}
        <button class="link" onclick={() => openFeature(run.feature_id!)}>{featureLabel(run.feature_ref)}</button>
      {:else}
        {featureLabel(run.feature_ref)}
      {/if}
    </div>
  {/if}
  {#if ws.question?.run_id === run.id && ws.question.status === 'pending'}
    <Card class="details">
      <h3>Allow a command?</h3>
      <p>{ws.question.fields[0].question}</p>
      <div><button class="link" onclick={() => ws.openThread(run.conversation_id)}>Answer in chat</button></div>
    </Card>
  {:else if run.question}
    <Card class="details">
      <h3>Question for you</h3>
      <p>{pauseLine(run.question, run)}</p>
      {#if run.delivery?.stage === 'escalated' && run.delivery.escalations?.length}
        <Escalation run={run.id} escalation={run.delivery.escalations.at(-1)!}/>
      {:else if run.delivery?.stage === 'limited' && run.delivery.paused}
        <LimitPause run={run.id} pause={run.delivery.paused}/>
      {:else}
        <div><button class="link" onclick={() => ws.openThread(run.conversation_id)}>Reply in chat</button></div>
      {/if}
    </Card>
  {/if}
  {#if run.reserve_held}<Card class="details"><h3>Usage reserve</h3><p>{run.progress}</p><OverReserve run={run.id}/></Card>{/if}
  {#if run.delivery && !run.delivery.bot_pr && (active(run.status) || run.delivery.stage === 'limited')}
    {#key run.id}
      <Card class="details">
        <h3>Models</h3>
        <p class="small dim">Your pick for a seat applies from its next step for the rest of this work.</p>
        <RouteSwitch run={run.id} delivery={run.delivery}/>
      </Card>
    {/key}
  {/if}
  {#if run.mixed_helpers}
    {#key run.id}
      <Card class="details"><HelperReceipt receipt={run.mixed_helpers}/></Card>
    {/key}
  {/if}
  {#if run.timing}
    {#key run.id}
      <Timeline {run} timing={run.timing} {inspect}/>
    {/key}
  {/if}
  {#if run.delivery}
    {#key run.id}
      <DeliveryReview {run} delivery={run.delivery} {inspect}/>
    {/key}
  {:else}
    <Card class="details">
      <div class="row wrap">
        <h3 class="grow">Verification · {run.dev}</h3>
        <RunStatus {run} {...outcome(run, changedDev(run, ws.project!))} written/>
      </div>
      {#if run.check_advice}
        <p class="warn">Unverified. {run.check_advice}</p>
        <details>
          <summary>Original message at completion</summary>
          <p>{pauseLine(run.progress, run)}</p>
        </details>
      {:else if run.progress}<p>{pauseLine(run.progress, run)}</p>{/if}
      {#if run.packs.length}<p>Add-ons · {run.packs.join(', ')}</p>{/if}
      {#if run.kind === 'sprint'}<p>Independent review off</p>{/if}
      {#if run.worktree_may_be_newer}
        <p class="warn">The worktree may have changed since this run.</p>
      {/if}
      {#if changedDev(run, ws.project!) && !run.check_advice}
        <p class="warn">The dev target changed. Recheck on the current target.</p>
      {/if}
      {#if run.verify}<code>$ {run.verify}</code>{:else}<span class="warn">No verification command was configured at launch.</span>{/if}
      <CheckReceipts checks={run.checks}/>
      {#if run.checks?.length}
        <p>Candidate tree · <code>{run.checks[0].tree}</code> · Environment {run.environment_revision}</p>
      {/if}
      {#if run.verification}
        <details open={run.status !== 'verified' && !run.checks?.length}>
          <summary>Verification log</summary>
          <pre>{run.verification}</pre>
        </details>
      {/if}
      {#if run.worktree}<p>Worktree <code>{run.worktree}</code></p>{/if}
    </Card>
  {/if}
  {#if run.diff}
    <h3>Changes <span class="dim small">· {files.length} {files.length === 1 ? 'file' : 'files'}</span></h3>
    {#if run.diff_truncated}<p class="warn">Partial preview. Download the full patch.</p>{/if}
    {#each files as file}
      <Card as="details" class="patch" open>
        <summary>{file.path} <span class="good">+{file.added}</span> <span class="bad">−{file.removed}</span></summary>
        <pre><code>{#each file.lines as line}<span class={line.type}>{line.text || ' '}</span>{/each}</code></pre>
      </Card>
    {/each}
  {:else}
    <p class="dim small">No patch recorded for this run.</p>
  {/if}
</div>

{#if approved && (linked || handoff === run.id)}
  <div class="handoff">
    <Dialog title="Git handoff" close={closeHandoff}>
      {#await import('./GitHandoff.svelte')}
        <p class="dim small" role="status">Opening Git handoff…</p>
      {:then panel}
        {#key run.id}<panel.default {run} {linked} {canCheck} round={approved}/>{/key}
      {:catch}
        <p role="alert">Handoff unavailable. Reload or close this panel to download the patch.</p>
      {/await}
    </Dialog>
  </div>
{/if}

{#if unit}
  <Dialog title={unit.kind === 'report' ? 'Read-only report' : 'DEV build'} close={() => selected = undefined}>
    {#await import('./UnitDetails.svelte')}
      <p class="dim small" role="status">Opening work unit…</p>
    {:then details}
      <details.default {run} {unit}/>
    {:catch}
      <p role="alert">Couldn’t open this unit. Reload the page to try again.</p>
    {/await}
  </Dialog>
{/if}

<style>
  .handoff { display: contents }
  .controls:empty { display: none }
  .handoff :global(dialog) { width: min(660px, 94vw) }
  .picker { flex-basis: 210px }
  .scope, .scope .link { white-space: normal; overflow-wrap: anywhere; text-align: left }
  @media (max-width: 600px) {
    .transfer .picker { flex-basis: 100% }
    .transfer :global(.btn) { flex: 1 1 auto; padding-inline: 8px }
  }
  .review { flex: 1; overflow: auto; padding: 18px var(--gutter); font-size: 13px }
  .review > *, .review > :global(.surface.details), .review > :global(.surface.patch) { margin-bottom: 14px }
  :global(.surface.details) { display: grid; grid-template-columns: minmax(0,1fr); gap: 9px; padding: 16px; overflow-wrap: anywhere; color: var(--dim) }
  :global(.surface.details) h3, code { color: var(--ink) }
  summary { cursor: pointer; color: var(--soft); overflow-wrap: anywhere }
  pre { font-size: 12px; line-height: 1.65; overflow-x: auto; background: var(--canvas); padding: 8px 0 }
  :global(.surface.details) pre { max-height: 240px; padding: 10px; margin-top: 6px }
  :global(.surface.patch) { overflow: hidden }
  :global(.surface.patch) summary { padding: 11px 14px; font: 12px var(--mono) }
  :global(.surface.patch) code { display: block; min-width: 100%; width: max-content }
  :global(.surface.patch) code span { display: block; padding: 0 14px }
  .add { background: #193326; color: #b7f4ca }
  .remove { background: #3b2027; color: #ffbec2 }
  .hunk { color: var(--accent); background: var(--selection) }
  :global([data-theme=Light]) .add { background: #d8f6e5; color: #145337 }
  :global([data-theme=Light]) .remove { background: #ffe4e4; color: #8c2031 }
</style>
