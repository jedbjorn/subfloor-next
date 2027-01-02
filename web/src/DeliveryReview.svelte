<script lang="ts">
  import { pauseLine } from './resume'
  import Download from '@lucide/svelte/icons/download'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import ChevronRight from '@lucide/svelte/icons/chevron-right'
  import { active, type Delivery, type DeliveryRound, type Run } from './api'
  import { describeLead } from './models.svelte'
  import { plannerOf, canSteer, changedDev, checkLabel, concluded, liveRound, outcome, prerequisites, repairText, roundName, turnText, unitLabel, unitState } from './delivery'
  import { reference, specLabel } from './references'
  import { workspace as ws } from './workspace.svelte'
  import { openDoc } from './planView'
  import RunStatus from './RunStatus.svelte'
  import { Button, Card, Status, Tag } from './lib/ui'
  import { checkStates, unitStatus } from './statusMap'
  import Outputs from './Outputs.svelte'
  import Cancel from './Cancel.svelte'
  import Hold from './Hold.svelte'
  import CheckReceipts from './CheckReceipts.svelte'
  import { botLabel } from './github'
  import GitHubResults from './GitHubResults.svelte'
  import Liberties from './Liberties.svelte'
  import CardOutcome from './CardOutcome.svelte'
  import UnitRuns from './UnitRuns.svelte'
  import AgentAssignments from './AgentAssignments.svelte'
  import Verified from './Verified.svelte'

  let { run, delivery, inspect }: { run: Run; delivery: Delivery; inspect: (id: number) => void } = $props()
  let title = $derived(run.kind === 'sprint' ? 'Sprint review' : 'Build review')
  let outdated = $derived(changedDev(run, ws.project!))
  let updates = $derived(run.inputs.filter(i => i.status === 'accepted'))
  let current = $derived(delivery.rounds.at(-1))
  let units = $derived([...(delivery.units ?? [])].sort((a,b) => a.order - b.order))
  let report = $derived('/api/runs/' + run.id + '/report')
  let flags = $derived(new Set(delivery.rounds.flatMap(r => r.flags ?? [])))
  const verdict = {
    approved: 'Approved', changes_requested: 'Changes requested', inconclusive: 'Inconclusive',
    failed: 'Rejected', stalled: 'Stalled',
  }
</script>

<Card as="section" class="delivery-review" aria-label={title}>
  <div class="row wrap">
    <h3 class="grow">{title}{#if delivery.yolo} <Tag tone="accent" title="Delivered without stopping to ask">YOLO</Tag>{/if}</h3>
    <RunStatus {run} {...outcome(run, outdated)} written/>
    {#if units.length && canSteer(run)}
      <button class="link" disabled={ws.stale} onclick={() => ws.openThread(run.conversation_id)}>Steer DEV</button>
    {/if}
  {#if run.delivery && run.status === 'blocked' && !run.cancel_requested && !run.question && !run.resume_ms}
    <div class="row"><Hold {run} stopped/><Cancel {run}/></div>
  {/if}
    {#if active(run.status)}<Cancel {run}/>{/if}
  </div>
  {#if run.assignments?.length}<AgentAssignments steps={run.assignments}/>{/if}
  {#if outdated}
    <p class="warn">The dev target changed. Recheck on the current target.</p>
  {/if}
  {#if run.worktree_may_be_newer}
    <p class="warn">The worktree may have changed. Use the recorded patches.</p>
  {/if}
  {#if delivery.bot_pr}
    {const source = $derived(delivery.bot_pr)}
    {const receipt = $derived(delivery.bot_receipt)}
    <div>
      <a href={'https://github.com/' + source.repository + '/pull/' + source.number} target="_blank" rel="noopener noreferrer">
        Dependabot {botLabel(source)} <ExternalLink size={13}/>
      </a>
      {#if source.from}
        <p>Locked <code>{source.from}</code> → <code>{source.to}</code></p>
      {:else if source.files?.length}
        <p>{source.files.length === 1 ? '1 file' : source.files.length + ' files'} changed</p>
      {/if}
      {#if current?.tree && current.tree !== source.tree && run.status !== 'verified'}
        <p class="warn">The local repair differs from the original PR.</p>
      {/if}
      <details>
        <summary>Original PR source · <code>{source.head.slice(0, 10)}</code></summary>
        <div class="scope">
          <strong>{source.repository}</strong>
          <p>Head · <code>{source.head}</code></p>
          <p>Base · <code>{source.base}</code></p>
          <p>Tree · <code>{source.tree}</code></p>
          {#if receipt}
            <p class="dim">At assessment · {new Date(receipt.checked_ms).toLocaleString()}{receipt.ci === 'off' ? ' · CI off' : ''}</p>
            <GitHubResults result={receipt}/>
          {/if}
        </div>
      </details>
    </div>
  {/if}
  {#if delivery.conclusion && concluded(run)}
    {const close = $derived(delivery.conclusion)}
    <div>
      <h4>{close.planner ? 'PLN summary' : 'Summary'}</h4>
      <p>{close.summary}</p>
      {#if close.planner}<p class="dim small">{describeLead(close.planner)}{close.route_reason ? ' · ' + close.route_reason : ''}</p>{/if}
    </div>
    {#if close.spec_id}
    <div class="row wrap">
      <Button variant="primary" href={report} target="_blank" rel="noreferrer">Open report <ExternalLink size={14}/></Button>
      <Button href={report + '?download=true'} download><Download size={14}/> Save offline</Button>
    </div>
    <p class="small dim">Offline copies include private proof. You control release.</p>
    <div class="published">
      {#each [close.doc_id, close.spec_id].filter(id => id !== undefined) as id}
        {const records = $derived(run.delivery_documents)}
        {const label = $derived(records?.doc && records.doc.id === id ? reference(records.doc, 'Doc') :
          records?.spec.id === id ? specLabel(records.spec) + ' · Frozen' : id === close.spec_id ? 'Frozen spec unavailable' : 'Doc unavailable')}
        {#if ws.plan.docs.some(d => d.id === id)}
          <button class="link" onclick={() => openDoc(id)}>{label}</button>
        {:else}
          <span class="dim">{label}</span>
        {/if}
      {/each}
    </div>
    {/if}
  {:else}
    {#if run.progress && run.progress.toLowerCase() !== run.status}<p>{pauseLine(run.progress, run)}</p>{/if}
    {#if run.spec_changed}<p class="warn small">The spec changed since launch. This work keeps the spec it started with.</p>{/if}
    {#if active(run.status) && delivery.stage === 'repair' && delivery.repairer}
      <p class="small dim">DEV repair {liveRound(delivery) - 1} · {describeLead(delivery.repairer)}</p>
    {/if}
    {#if !active(run.status) && run.status !== 'verified' && !run.question}
      <p class="small dim">No automatic retry. Check the evidence before continuing.</p>
    {/if}
  {/if}
  {#if run.card}<CardOutcome run={run.id} card={run.card} name="Roadmap card"/>{/if}
  {#if delivery.liberties}<Liberties report={delivery.liberties}/>{/if}
  {#if flags.size}
    <div class="row wrap">
      <b>Project flags</b>
      {#each flags as id}
        {const flag = $derived(ws.plan.flags.find(f => f.id === id))}
        {const published = $derived(run.delivery_flags?.find(f => f.id === id))}
        {const label = $derived(published ? reference(published, 'Flag') : 'Flag unavailable')}
        {#if flag}
          <button class="link" onclick={() => ws.navigate({ tab: 'Flags', flag: id, stream: undefined })}>
            {label}{flag.resolved ? ' · Resolved' : ''}
          </button>
        {:else}
          <span class="dim small">{label}</span>
        {/if}
      {/each}
    </div>
  {/if}
  {#if delivery.plan}
    {const plan = $derived(delivery.plan)}
    <details open={!plan.feasible}>
      <summary>PLN · {plan.feasible ? 'Feasible' : 'Blocked'} · {describeLead(plan.planner)}</summary>
      <div class="scope">
        {#if plan.route_reason}<p>{plan.route_reason}</p>{/if}
        <p>{plan.reason}</p>
        {#if plan.spec}<strong>Implementation spec</strong><p>{plan.spec}</p>{/if}
        <p>Planning tree · <code>{plan.tree}</code></p>
      </div>
    </details>
  {/if}
  {#if run.unit_runs?.length}
    <UnitRuns {run}/>
  {:else if units.length}
    <div class="units">
      <h4>{units.length} work units <span class="dim">· Execution order · Limit {delivery.max_units}</span></h4>
      {#each units as unit (unit.id)}
        {const state = $derived(unitState(unit, active(run.status)))}
        <button onclick={() => inspect(unit.id)} aria-haspopup="dialog">
          <span class="grow">
            {reference({ number: unit.id, title: unit.title })}
            <small class="dim">{unit.kind === 'report' ? 'Read-only report' : 'Build'} · {prerequisites(unit, units)}</small>
          </span>
          <Status state={unitStatus(state)} label={state} embedded live={false}/>
          <ChevronRight class="dim" size={14}/>
        </button>
      {/each}
    </div>
  {:else if delivery.max_units && delivery.max_units > 1}
    <p class="dim small">{delivery.plan?.feasible ? 'Single DEV build' : 'DEV work units'} · Limit {delivery.max_units}</p>
  {/if}
  <details>
    <summary>Requirements · {updates.length} accepted {updates.length === 1 ? 'update' : 'updates'}</summary>
    <div class="scope">
      <strong>Original assignment</strong>
      <p>{run.prompt}</p>
      {#each updates as update, i}
        <strong>Accepted update {i + 1} · {update.stage === 'repair' ? 'DEV repair ' + ((update.round ?? 2) - 1) : update.unit ? unitLabel(update.unit, units) : 'DEV'}
          {update.provider ? ' · ' + update.provider : ''}</strong>
        <p>{update.body}</p>
      {/each}
      {#if delivery.scope}
        <strong>Saved project context</strong>
        <p>{delivery.scope}</p>
      {/if}
    </div>
  </details>
  <div class="check">
    <h4>Saved check · {run.dev} · Environment {run.environment_revision}</h4>
    <code>$ {run.verify}</code>
    {#if run.packs.length}<p class="small dim">Add-ons · {run.packs.join(', ')}</p>{/if}
    {#if delivery.live_drive}
      <details>
        <summary>Live drive scenario</summary>
        <pre>{delivery.live_drive}</pre>
      </details>
    {/if}
  </div>
  {#if current}
    {@render roundDetails(current, delivery.rounds.length)}
    {#each delivery.rounds.slice(0, -1) as previous, i}
      <details class="earlier" open={!current.verdict && !active(run.status)}>
        <summary>Round {i + 1} · {previous.sync ? roundName(delivery.rounds, i) : previous.verdict ? verdict[previous.verdict] : checkLabel(previous.check, false)}</summary>
        {@render roundDetails(previous, i + 1)}
      </details>
    {/each}
  {:else if !delivery.parallel}
    <div class="small dim">
      <p><b>DEV selected</b> {describeLead(run.lead_policy?.primary ?? run)}</p>
      <p><b>REV selected</b> {describeLead(delivery.reviewer)}</p>
    </div>
    <p class="dim">{active(run.status) ? 'Waiting for candidate evidence.' : units.length ? 'No combined check recorded.' : 'No candidate evidence recorded.'}</p>
  {/if}
  <details>
    <summary>Worktree and model selection</summary>
    {#if run.worktree}<p class="path"><code>{run.worktree}</code></p>{/if}
    {#if delivery.planner}<p>PLN · {describeLead(delivery.planner)}</p>{/if}
    {#if delivery.planner_fallback}<p>PLN fallback · {describeLead(delivery.planner_fallback)}</p>{/if}
    <p>DEV · {describeLead(run.lead_policy?.primary ?? run)}</p>
    {#if run.lead_policy?.fallback}<p>DEV fallback · {describeLead(run.lead_policy.fallback)}</p>{/if}
    <p>REV · {describeLead(delivery.reviewer)}</p>
    {#if delivery.fallback}<p>REV fallback · {describeLead(delivery.fallback)}</p>{/if}
    <p>{repairText(delivery.repairs ?? 1, delivery.review_rounds)} · {turnText(delivery.repairs ?? 1, plannerOf(delivery), delivery.max_units)}</p>
  </details>
</Card>

{#snippet roundDetails(round: DeliveryRound, number: number)}
  <article aria-label={'Round ' + number}>
    <div class="row wrap">
      <h4>Round {number} · {roundName(delivery.rounds, number - 1, !!units.length)}</h4>
      <span class="grow dim"><Status state={round.check === 'pending' && !active(run.status) ? 'stopped' : checkStates[round.check]}
        label={checkLabel(round.check, active(run.status))} written/></span>
      {#if round.has_patch}
        <a href={'/api/runs/' + run.id + '/patch?round=' + number} download>
          <Download size={13}/> Round {number} patch
        </a>
      {/if}
    </div>
    {#if round.binary_omitted}<p class="warn">REV saw text only. Download the patch to inspect binaries.</p>{/if}
    <CheckReceipts checks={round.checks}/>
    {#each round.before ?? [] as was}
      <p class="dim">{was.label} {was.red ? 'failed before this change too.' : 'passed before this change.'}</p>
    {/each}
    <details>
      <summary>Candidate <code>{round.tree?.slice(0, 10) || 'unavailable'}</code> · Verification log</summary>
      <p>Base · <code>{round.base || 'Unavailable'}</code></p>
      <p>Tree · <code>{round.tree || 'Unavailable'}</code></p>
      {#if round.verification}
        <pre>{round.verification}</pre>
      {:else}
        <p class="dim">No check output recorded.</p>
      {/if}
    </details>
    {#if round.drive}
      {const drive = $derived(round.drive)}
      <div class="drive">
        <details>
          <summary>Live drive · {drive.passed ? 'Passed' : 'Failed'} · Interaction log</summary>
          <pre>{drive.log || 'No interaction output recorded.'}</pre>
          {#each drive.proofs as proof}
            <p class="small">{proof.name} · SHA-256 <code>{proof.sha256}</code></p>
          {/each}
        </details>
        {#if drive.omitted}<p class="warn">Some proof files could not be collected.</p>{/if}
        {#each drive.proofs as proof}
          {const item = $derived(run.outputs.find(o => o.id === proof.id))}
          {#if item}<Outputs items={[item]}/>{:else}<span class="dim">{proof.name} · Unavailable</span>{/if}
        {:else}
          <span class="dim small">No proof files captured.</span>
        {/each}
      </div>
    {:else if delivery.live_drive && !active(run.status)}
      <p class="warn">No Live drive result recorded.</p>
    {/if}
    <div class="people small">
      <div>
        <b>{number === 1 && delivery.bot_pr ? 'DEV assessment' : units.length && number === 1 ? 'Last editing DEV' : 'DEV'}</b> {describeLead(round.developer ?? (number > 1 && delivery.repairer ? delivery.repairer : run))}
        {const reason = $derived(round.developer ? round.dev_route_reason : number > 1 ? delivery.repair_route_reason : run.route_reason)}
        {#if reason}<p>{reason}</p>{/if}
      </div>
      <div>
        <b>{round.reviewer ? 'REV' : 'REV selected'}</b> {describeLead(round.reviewer ?? delivery.reviewer)}
        {#if round.route_reason}<p>{round.route_reason}</p>{/if}
      </div>
    </div>
    {#if round.sync?.checked}<p class="dim">Not run again. The check of round {round.sync.checked} stands.</p>{/if}
    {#if round.sync?.carried}<p class="dim">REV’s approval of round {round.sync.carried} stands.</p>{/if}
    {#if round.ci?.failing.length}
      <p><Status state="failed" label={'Failed on GitHub · ' + round.ci.failing.join(', ')} size="dense" written/></p>
    {/if}
    {#if !round.verdict && !active(run.status)}
      <p class="warn">No REV verdict recorded.</p>
    {/if}
    {#if round.evidence}
      <div><h4>REV evidence{round.accepted ? ' · Accepted by you' : round.verdict ? ' · ' + verdict[round.verdict] : ''}</h4><p>{round.evidence}</p></div>
    {:else if round.verdict}
      <p class="warn">No review evidence recorded.</p>
    {/if}
    {#if round.unrelated}
      <div><h4>Not from this change · {round.unrelated.title}</h4><p>{round.unrelated.why}</p></div>
    {/if}
    {#if round.gaps}
      <div><h4>Remaining gaps</h4><p>{round.gaps}</p></div>
    {/if}
    {#if round.verified}<Verified found={round.verified}/>{/if}
    {#each round.findings ?? [] as finding}
      <div class="finding">
        <h4><span class={finding.severity === 'high' ? 'bad' : finding.severity === 'medium' ? 'warn' : 'dim'}>{finding.severity}</span>
          · {finding.title}</h4>
        <p>{finding.body}</p>
      </div>
    {/each}
  </article>
{/snippet}

<style>
  :global(.delivery-review), article, .scope, .people { display: grid; grid-template-columns: minmax(0,1fr); gap: 10px }
  :global(.delivery-review) { padding: 16px; margin-bottom: 14px; overflow-wrap: anywhere; color: var(--soft) }
  h3, h4 { color: var(--ink) }
  h3.grow, article .row > span.grow { flex-basis: max-content }
  p, code { white-space: pre-wrap }
  code { font-size: 12px }
  .path { margin: 6px 0 }
  summary { color: var(--accent); cursor: pointer; padding: 3px 0 }
  .scope, pre { background: var(--canvas); border-radius: 6px; padding: 12px; margin-top: 6px }
  pre { font-size: 12px; max-height: 240px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere }
  article { border-block: 1px solid var(--line); padding-block: 12px }
  .earlier article { margin-top: 8px }
  .people { color: var(--dim); gap: 5px }
  .drive { display: flex; flex-wrap: wrap; align-items: center; gap: 8px }
  .drive details { min-width: 0 }
  .drive details[open] { width: 100% }
  .finding span { text-transform: capitalize }
  .units { background: var(--canvas); border-radius: 8px; padding: 10px 12px 4px }
  .units h4 { padding-bottom: 6px }
  .units .dim { font-weight: 400 }
  .units button { width: 100%; gap: 10px; text-align: left; padding: 7px 0; border-top: 1px solid var(--line) }
  .units button:hover { color: var(--accent) }
  .units small { display: block }
  .published { display: grid; gap: 5px; justify-items: start }
  .link { text-align: left; white-space: normal; overflow-wrap: anywhere }
  a[download] { display: inline-flex; gap: 4px; align-items: center; color: var(--accent); text-decoration: none }
  b { color: var(--soft); font: 600 12px var(--mono); margin-right: 5px }
  @media (min-width: 1050px) { .people { grid-template-columns: 1fr 1fr } }
  @media (max-width: 600px) {
    :global(.delivery-review) { padding: 12px }
    summary, .link { padding-block: 6px }
  }
</style>
