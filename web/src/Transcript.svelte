<script lang="ts">
  import { result } from './visibleResults'
  import { tick, untrack } from 'svelte'
  import ArrowDown from '@lucide/svelte/icons/arrow-down'
  import GitCompare from '@lucide/svelte/icons/git-compare'
  import Play from '@lucide/svelte/icons/play'
  import History from '@lucide/svelte/icons/history'
  import Layers from '@lucide/svelte/icons/layers'
  import Terminal from '@lucide/svelte/icons/terminal'
  import CornerDownLeft from '@lucide/svelte/icons/corner-down-left'
  import Forward from '@lucide/svelte/icons/forward'
  import { subagentCount } from './team'
  import { active, message, timestamp, type Run, type LiveInput, type LiveQuestion as Batch } from './api'
  import { describeLead, providers } from './models.svelte'
  import { activeUnit, changedDev, outcome, prerequisites, unitLabel, workLabel } from './delivery'
  import { featureLabel, reference, specLabel } from './references'
  import { workspace as ws } from './workspace.svelte'
  import Cancel from './Cancel.svelte'
  import Hold from './Hold.svelte'
  import Markdown from './Markdown.svelte'
  import OperationAnswer from './OperationAnswer.svelte'
  import MachineSetup from './MachineSetup.svelte'
  import Outputs from './Outputs.svelte'
  import RunStatus from './RunStatus.svelte'
  import AgentAssignments from './AgentAssignments.svelte'
  import Leftovers from './Leftovers.svelte'
  import ExposureMark from './ExposureMark.svelte'
  import { Button, QuickIcon, Status } from './lib/ui'
  import { deliveryStates, jobStates } from './statusMap'
  import SaveToDocs from './SaveToDocs.svelte'
  import RoleHandoff from './RoleHandoff.svelte'
  import { sourceReference, turnId } from './roleHandoff'
  import OverReserve from './OverReserve.svelte'
  import LaunchForm from './LaunchForm.svelte'
  import LaunchCard from './LaunchCard.svelte'
  import HandoffCard from './HandoffCard.svelte'
  import { launchKinds, openProposal } from './launchOptions'
  import SpecReport from './SpecReport.svelte'
  import SplitReply from './SplitReply.svelte'
  import TurnContext from './TurnContext.svelte'
  import HelperReceipt from './HelperReceipt.svelte'
  import ResearchReceipt from './ResearchReceipt.svelte'
  import RecordReceipts from './RecordReceipts.svelte'
  import EntryReceipts from './EntryReceipts.svelte'
  import { receiptsByRun } from './entries'
  import CardOutcome from './CardOutcome.svelte'
  import JobPanel from './JobPanel.svelte'
  import { jobLabel, wakeLabel } from './jobs'
  import { pauseLine, resumeLine } from './resume'
  import LimitPause from './LimitPause.svelte'
  import LiveQuestion from './LiveQuestion.svelte'
  import QuestionReceipt from './QuestionReceipt.svelte'
  import AnsweredCard from './AnsweredCard.svelte'
  import AskedEntry from './AskedEntry.svelte'
  import type { AnswerCard } from './questions'
  import { projectQuestions } from './questions.svelte'
  import RoleMessage from './RoleMessage.svelte'
  import SentFiles from './SentFiles.svelte'
  import { startedWith } from './starters'
  import { party } from './roleMessages'
  import { chatContext } from './chatContext.svelte'
  import { marker } from './chatStatus'
  import ChevronsDownUp from '@lucide/svelte/icons/chevrons-down-up'

  let { restore, canRestore }: { restore: (body: string) => void; canRestore: boolean } = $props()
  let job = $state<number>()
  // Compactions sit under the turn they followed (`src/compaction.rs`).
  let compactions = $derived.by(() => {
    const byRun = new Map<string, import('./chatStatus').Compaction[]>()
    if (chatContext.cid !== ws.thread?.id) return byRun
    for (const k of chatContext.value?.compactions ?? []) {
      if (k.run_id) byRun.set(k.run_id, [...byRun.get(k.run_id) ?? [], k])
    }
    return byRun
  })
  let plan = $state.raw<Run>()
  let review = $state.raw<Run>()
  let handoff = $state.raw<Run>()
  let launching = $state.raw<Run>()
  let arrived = $state(false)
  // Turns seen at work in this view. When such a turn's reply lands with a
  // proposal, the launch form opens by itself, unless the person is in the
  // middle of typing or another dialog is up: then the card on the reply waits.
  const watched = new Set<string>()
  $effect(() => {
    for (const run of ws.runs) if (active(run.status)) watched.add(run.id)
    const last = ws.runs.at(-1)
    if (!last?.launch || active(last.status) || !watched.delete(last.id)) return
    const field = document.activeElement
    const typing = (field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement) && !!field.value.trim()
    if (openProposal(ws.runs) === last && !typing && !document.querySelector('dialog[open]')) {
      arrived = true
      launching = last
    }
  })
  let scroll: HTMLDivElement
  let height = $state(0)
  let nearEnd = $state(true)
  let questionBelow = $state(false)
  let loading = $state(false)
  let exhausted = $state(false)
  let error = $state('')
  let seeking = $state(false)
  let turn = $derived(ws.route.turn)
  let found = $derived(turn && ws.runs.some(run => run.id === turn))
  let unavailable = $derived(turn && (!turnId.test(turn) || exhausted || ws.runs.length < 50))
  let batch = $derived(ws.question?.status === 'pending' ? ws.question : undefined)
  let start = $derived(ws.runs.length < 50 || exhausted ? startedWith(ws.thread?.starter) : undefined)
  let scope = $derived(ws.plan.features.find(feature => feature.id === ws.previous?.feature_id))
  // What the engine did to the person's entries, under the reply each belongs to.
  let engine = $derived(receiptsByRun(ws.data?.entry_receipts ?? []))

  // Handoff links identify exact turns. A thread's latest assignment can
  // change, so only label a source that is present in this private view.
  function sourceLabel(conversation: string, turn: string) {
    const same = (r: { id: string; conversation_id: string }) => r.id === turn && r.conversation_id === conversation
    const source = ws.linkedRuns.find(same) ?? ws.data!.mini_sprints.find(same) ??
      ws.data!.sprints.find(same) ?? ws.plan.runs.find(same)
    if (!source) return ''
    return (source.work_ref ? ' · ' + workLabel(source) : '') +
      (source.feature_ref ? ' · ' + featureLabel(source.feature_ref) : '')
  }

  function latest() {
    if (!scroll) return
    const card = scroll.querySelector<HTMLElement>('.live-question')
    if (card) card.scrollIntoView({ block: 'start' })
    else scroll.scrollTop = scroll.scrollHeight
  }

  function exchanges(run: Run) {
    const answers = run.answers?.filter(a => a.place === 'live') ?? []
    if (!run.questions?.length && !answers.length) return run.inputs
    const at = (item: LiveInput | Batch | AnswerCard) => 'created_ms' in item ? item.created_ms : Date.parse(item.created_at)
    return [...run.inputs, ...run.questions?.filter(q => q.status !== 'pending') ?? [], ...answers].sort((a, b) => at(a) - at(b))
  }

  function position() {
    // A scroll queued during navigation can outlive the transcript.
    if (seeking || !scroll?.isConnected) return
    nearEnd = scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop < 80
    const card = batch && scroll.querySelector('.live-question')
    questionBelow = !!card && card.getBoundingClientRect().top >= scroll.getBoundingClientRect().bottom
  }

  async function older() {
    if (loading || exhausted) return
    loading = true
    // Keep the first visible batch in position, independent of changes to the last reply.
    const anchor = scroll.querySelector<HTMLElement>('.prompt')
    const start = anchor?.offsetTop ?? 0
    error = ''
    try {
      const count = await ws.loadOlder()
      exhausted = count < 50
      await tick()
      if (anchor?.isConnected && count > 0) scroll.scrollTop += anchor.offsetTop - start
    } catch (e) {
      error = message(e)
    } finally { loading = false }
  }

  // Only an explicit saved link may load history automatically. Keep the
  // normal paging cursor and stop after 100 older turns, even on a bad link.
  async function findTurn(id: string) {
    nearEnd = false
    seeking = true
    for (let page = 0; page < 2 && !found && !unavailable && !loading; page++) {
      await older()
      if (turn !== id || !scroll?.isConnected || error) break
    }
    await tick()
    if (turn === id && scroll?.isConnected && found) {
      scroll.querySelector('.reply.linked')?.scrollIntoView({ block: 'start' })
    }
    seeking = false
  }

  $effect(() => {
    const id = turn
    if (id) untrack(() => void findTurn(id))
  })

  let shown: string | undefined
  $effect(() => {
    ws.runs
    height
    const id = batch?.id
    if (shown !== id || (!id && untrack(() => nearEnd && !loading))) void tick().then(latest)
    else if (id && document.activeElement?.matches('.live-question input:focus')) {
      // On phones the soft keyboard may move a focused field beneath the footer.
      document.activeElement.scrollIntoView({ block: 'nearest' })
    }
    shown = id
  })
</script>

{#if turn && !found}
  <div class="lookup row wrap small" role="status">
    {#if unavailable}
      This result is unavailable in this chat.
    {:else if seeking}
      Looking for the saved result…
    {:else}
      <span>{error || 'The result may be further back in this chat.'}</span>
      <button class="link" disabled={loading} onclick={() => findTurn(turn!)}>Continue looking</button>
    {/if}
    <button class="link dim" onclick={() => ws.navigate({ turn: undefined })}>Dismiss</button>
  </div>
{/if}
<div class="transcript">
  <div class="scroll" data-result-chat={ws.thread?.id} bind:this={scroll} bind:clientHeight={height} role="log" aria-label="Conversation" onscroll={position}>
    <div class="messages">
      {#if ws.runs.length >= 50}
        <div class="history">
          {#if exhausted}
            <p class="dim small" role="status">Start of conversation</p>
          {:else}
            <Button type="button" disabled={loading} onclick={older}>
              <History size={15}/>{loading ? 'Loading…' : 'Load older turns'}
            </Button>
            {#if error}<p class="bad small" role="alert">{error}</p>{/if}
          {/if}
        </div>
      {/if}
      {#each ws.runs as run (run.id)}
        {const pending = $derived(active(run.status))}
        {const status = $derived(outcome(run, changedDev(run, ws.project!)))}
        {const unit = $derived(activeUnit(run.delivery))}
        {const woke = $derived(run.role_messages?.find(m => m.place === 'woke'))}
        {const replies = $derived(run.answers?.filter(a => a.place === 'woke') ?? [])}
        <div class="meta row wrap user">
          {#if start && run === ws.runs[0]}<span class="started"><QuickIcon name={start.key} size={16}/>{start.label}</span>{/if}
          {#if !run.work_ref || run.id !== ws.previous?.id || run.work_ref.id !== ws.thread?.work_ref?.id}
            <span>{run.setup ? 'Setup' : workLabel(run)}</span>
          {/if}
          {#if !run.spec_review && (run.feature_ref || run.feature_id) &&
            (!scope || scope.id !== run.feature_ref?.id || scope.title !== run.feature_ref.title)}
            <span>{featureLabel(run.feature_ref)}</span>
          {/if}
          <time title={timestamp(run.created_at, true)}>{timestamp(run.created_at)}</time>
          <strong>{run.live_drive || run.release_ended ? 'Release' : run.job_parent ? 'Job follow-up' : woke ? 'From ' + party(woke.from_role, woke.from_seat) : 'You'}</strong>
        </div>
        {const source = $derived(sourceReference(run.prompt))}
        {#if woke}
          <div class="woke"><RoleMessage message={woke}/></div>
        {:else if replies.length}
          {#each replies as card (card.id)}<AnsweredCard {card} role={ws.role}/>{/each}
        {:else if !run.unspoken}
        <div class="prompt">{#if source}{source.before}<a href={source.href} onclick={e => {
          if (!e.button && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey) {
            e.preventDefault()
            ws.navigate({ tab: 'Chats', conversation: source.conversation, turn: source.turn, context: undefined })
          }
        }}>Open source result{sourceLabel(source.conversation, source.turn)}</a>{source.after}{:else}{run.prompt}{/if}</div>
        {/if}
        {#if run.files?.length}<SentFiles files={run.files}/>{/if}
        {#each run.role_messages?.filter(m => m.place === 'read') ?? [] as note (note.id)}
          <div class="woke"><RoleMessage message={note}/></div>
        {/each}
        {#each run.answers?.filter(a => a.place === 'read') ?? [] as card (card.id)}<AnsweredCard {card} role={ws.role}/>{/each}
        {#if run.spec_review}
          {const source = $derived(run.spec_review)}
          {const current = $derived(ws.plan.docs.find(d => d.id === source.document_id))}
          <div class="spec row wrap small">
            <button class="link" onclick={() => review = run}>
              View {specLabel(source)}{source.feature_id || source.feature_ref ? ' · ' + featureLabel(source.feature_ref) : ''}
            </button>
            {#if !current}<Status state="warning" label="Historical · Document unavailable" size="dense" written/>
            {:else if current.revision !== source.revision}<Status state="warning" label={'Historical · v' + current.revision + ' is current'} size="dense" written/>
            {/if}
          </div>
        {/if}
        {#each exchanges(run) as item (item.id)}
          {#if 'fields' in item}
            <QuestionReceipt batch={item} unit={item.unit ? unitLabel(item.unit, run.delivery?.units) : undefined}/>
          {:else if 'items' in item}
            <AnsweredCard card={item} role={ws.role}/>
          {:else}
            {const retry = $derived(item.status === 'missed' || item.status === 'unconfirmed')}
            {const provider = $derived(providers[item.provider ?? run.provider])}
            {const at = $derived(item.accepted_at ?? item.created_at)}
            <div class="update prompt">
              <div class="row wrap receipt">
                <strong>{item.stage === 'repair' ? 'Repair update' : 'Live update'}
                  {item.stage === 'repair' && item.round ? '· DEV repair ' + (item.round - 1) : item.unit ? '· ' + unitLabel(item.unit, run.delivery?.units) : ''}</strong>
                <Status state={deliveryStates[item.status]} live={false} written={retry}
                  label={{ pending: 'Queued for ' + provider, sending: 'Sending to ' + provider + '…',
                    accepted: 'Accepted by ' + provider, missed: 'Not delivered', unconfirmed: 'Delivery unconfirmed' }[item.status]}/>
                <time class="dim" datetime={at} title={(item.accepted_at ? 'Accepted ' : 'Submitted ') + timestamp(at, true)}>{timestamp(at)}</time>
              </div>
              {#if !item.unspoken}{item.body}{/if}
              {#if retry}
                <div class="row wrap recovery">
                  {#if item.status === 'unconfirmed'}<small>Check the reply before resending.</small>{/if}
                  {#if !item.unspoken}
                    <button class="link" disabled={!canRestore} title={canRestore ? 'Copy this update to the composer' : 'Finish your current draft first'} onclick={() => restore(item.body)}>
                      <CornerDownLeft size={13}/> Use as draft
                    </button>
                  {/if}
                </div>
              {/if}
            </div>
            {#if item.files?.length}<SentFiles files={item.files}/>{/if}
          {/if}
        {/each}
        {#if !pending}
          <div class="meta row wrap">
            <span class="row role"><Layers size={15}/>{run.live_drive ? 'REV' : ws.role + (run.lane ? ' ' + run.lane : '')}</span>
            {#if run.finished_at}<time title={timestamp(run.finished_at, true)}>{timestamp(run.finished_at)}</time>{/if}
            <RunStatus {run} {...status} past={run.id !== ws.runs.at(-1)?.id}/>
            <ExposureMark run={run.id}/>
            {#if run.id === turn}<span class="accent">Linked result</span>{/if}
          </div>
        {/if}
        <article class={['reply', { pending, waiting: batch?.run_id === run.id, linked: run.id === turn }]}>
          {#if run.assignments?.length}<AgentAssignments steps={run.assignments}/>{/if}
          {#if run.leftovers}<Leftovers run={run.id} leftovers={run.leftovers.filter(left => left.source !== 'cleanup')}/>{/if}
          {#if resumeLine(run)}<p class="small dim">{resumeLine(run)}</p>{/if}
          {#if !unit && run.route_reason && run.route_reason !== run.progress}
            <p class="small dim">{run.route_reason}</p>
          {/if}
          {#if run.setup && run.answer}
            <OperationAnswer text={run.answer} receipt={run.context_stats?.receipt}/>
            {#if ws.data!.is_owner && run.status === 'blocked'}
              <div><MachineSetup/></div>
            {/if}
          {:else if run.answer}
            <Markdown text={run.answer} outputs={run.outputs} receipt={result(run.result_id)}/>
          {/if}
          {#if unit}
            <div class="unit">
              <p class="dim small">{prerequisites(unit, run.delivery?.units)}{unit.developer ? ' · ' + describeLead(unit.developer) : ''}</p>
            </div>
          {/if}
          {#if run.input_open && run.live_message}<Markdown text={run.live_message} live/>{/if}
          {#each run.role_messages?.filter(m => m.place === 'sent') ?? [] as sent (sent.id)}
            <RoleMessage message={sent}/>
          {/each}
          {#if run.asked}<AskedEntry asked={run.asked} role={ws.role} show={() => projectQuestions.show(ws.role)}/>{/if}
          {const warning = $derived(/Output warning|did not close properly|may not have arrived/.test(run.progress))}
          {#if pending}
            <div class="row wrap current">
              <RunStatus {run} {...status} prominent/>
              {#if run.on_hold && !run.cancel_requested}
                <small class="dim">Work pauses after this step. Merges you allowed wait until you resume.</small>
              {/if}
              <Cancel {run}/>
            </div>
          {:else if run.resume_ms && run.limited?.offer && !run.delivery}
            <LimitPause run={run.id} turn offer={{ from: run.provider, lead: run.limited.offer }} pause={{ seat: ws.role }}/>
          {:else if run.progress && (!run.answer || warning || ['failed','blocked'].includes(run.status))}
            <p class={['progress', run.status === 'failed' ? 'bad' : warning || run.status === 'blocked' && !run.resume_ms && run.limited?.choice !== 'close' ? 'warn' : 'dim']}>{pauseLine(run.check_advice ?? run.progress, run)}</p>
            {#if run.resume_ms && !run.delivery}
              <LimitPause run={run.id} turn pause={{ seat: ws.role, reset_at: run.limited?.reset_at }}/>
            {/if}
          {:else if !run.answer}
            <span class="dim">No response recorded.</span>
          {/if}
  {#if run.delivery && run.status === 'blocked' && !run.cancel_requested && !run.question && !run.resume_ms}
    <div class="row"><Hold {run} stopped/><Cancel {run}/></div>
  {/if}
          {#if run.outputs.length}<Outputs items={run.outputs}/>{/if}
          {#if run.jobs.length}
            <div class="jobs">
              {#each run.jobs as command (command.id)}
                <button class="row" onclick={() => job = command.id} title="View log">
                  <Terminal size={14}/><span class="grow">{reference({ number: command.id, title: command.label }, 'Job')}</span>
                  {#if command.restarts}<small class="dim">Restarted</small>{/if}
                  <Status state={command.state === 'running' && command.cancel_requested ? 'waiting' : jobStates[command.state]}
                    label={jobLabel(command)} embedded live={false}/>
                </button>
              {/each}
              {#if run.job_wake !== 'off'}<small class="dim">{wakeLabel[run.job_wake]}</small>{/if}
            </div>
          {/if}
          {#if run.delivery && (pending || run.delivery.units?.length)}
            <div class="row wrap small dim">
              {#if run.delivery.units?.length}
                <button class="link" onclick={() => ws.navigate({ review: run.id })}>{run.delivery.units.length} work units · Timeline</button>
              {/if}
              <span class="mono">Initial DEV</span>
              <TurnContext {run}/>
            </div>
          {:else}
            <TurnContext {run}/>
          {/if}
          {#if run.subagents}<span class="small dim">{subagentCount(run.subagents)}</span>{/if}
          {#if run.mixed_helpers}<HelperReceipt receipt={run.mixed_helpers}/>{/if}
          {#if run.research?.length}
            <div class="research">
              {#each run.research as receipt (receipt.id)}<ResearchReceipt {receipt}/>{/each}
            </div>
          {/if}
          {const stream = $derived(ws.plan.features.find(f => f.id === (run.feature_ref?.id ?? run.feature_id))?.stream_id)}
          {#if run.records?.length}
            <RecordReceipts writes={run.records} {stream}/>
          {/if}
          {#each engine.get(run.id) as receipts (receipts[0].clean_up?.id)}<EntryReceipts {receipts} {stream}/>{/each}
          {#if run.card && !pending}<CardOutcome run={run.id} card={run.card} name={featureLabel(run.feature_ref ?? run.card.feature)}/>{/if}
          {#if run.launch && !pending}<LaunchCard turn={run.id} proposal={run.launch} disabled={ws.stale} open={() => { arrived = false; launching = run }}/>{/if}
          {#if run.handoff && !run.handoff.replaced && !pending}<HandoffCard {run} offer={run.handoff}/>{/if}
          {#if run.reserve_held && !pending && run.id === ws.runs.at(-1)?.id}<OverReserve run={run.id}/>{/if}
          {#if run.status === 'blocked' && run.route_reason === run.progress && !run.job_parent && !run.spec_review && !run.stream_split}
            <button class="link small" disabled={!canRestore} onclick={() => restore(run.prompt)}><CornerDownLeft size={13}/> Use as draft</button>
          {/if}
          {#if !pending && (run.kind !== 'ask' || run.answer || run.stream_split)}
            <div class="row wrap summary" {@attach result(run.result_id)}>
              {#if run.kind !== 'ask'}
                <Button size="sm" onclick={() => ws.navigate({ review: run.id })}>
                  <GitCompare size={14}/>{run.diff ? 'Review changes' : 'Review run'}
                </Button>
                <small class="dim">{run.dev} · {changedDev(run, ws.project!) ? 'Dev changed' : run.delivery
                  ? outcome(run).label ?? run.status : run.status === 'verified' ? 'Check passed' : 'Unverified'}</small>
              {/if}
              {#if run.stream_split}
                <SplitReply {run} source={run.stream_split}/>
              {/if}
              {#if run.answer}
                {#if run.plan_sprint}
                  <Button size="sm" onclick={() => ws.openThread(run.plan_sprint!.conversation_id, run.plan_sprint!.id)}>Go to sprint</Button>
                {:else if run.launch?.launched?.kind !== 'sprint' && !run.stream_split && ws.role === 'PLN' && ws.project!.mode !== 'solo' && run.status === 'complete' && run.answer.trim()}
                  <Button size="sm" disabled={ws.stale} onclick={() => plan = run}>
                    <Play size={14}/> {launchKinds.sprint.start} from plan
                  </Button>
                {/if}
                {#if (run.status === 'complete' || run.status === 'verified') && run.answer.trim()}
                  <Button size="sm" disabled={ws.stale} onclick={() => handoff = run}>
                    <Forward size={14}/> Ask another role
                  </Button>
                {/if}
                <SaveToDocs {run} text={run.answer} title={run.spec_review || run.stream_split ? ws.thread!.title : run.prompt.split('\n')[0]}/>
              {/if}
            </div>
          {/if}
        </article>
        {#each compactions.get(run.id) ?? [] as k (k.id)}
          {const mark = $derived(marker(k))}
          {#if mark}
            <div class={["compacted row small", !mark.ok && "bad"]} role="note">
              <ChevronsDownUp size={13}/>
              <span>{mark.text}</span>
              <time class="dim" datetime={k.finished_at ?? k.created_at} title={timestamp(k.finished_at ?? k.created_at, true)}>{timestamp(k.finished_at ?? k.created_at)}</time>
            </div>
          {/if}
        {/each}
        {#if batch && batch.run_id === run.id}
          {#key batch.id}
            <LiveQuestion {batch} {run}/>
          {/key}
        {/if}
      {/each}
    </div>
  </div>
  {#if !nearEnd && (!batch || questionBelow)}
    <button class="icon latest" onclick={latest} aria-label="Jump to latest" title="Jump to latest"><ArrowDown size={16}/></button>
  {/if}
</div>
{#if job}<JobPanel initial={job} close={() => job = undefined}/>{/if}
{#if handoff}<RoleHandoff run={handoff} close={() => handoff = undefined}/>{/if}
{#if review}<SpecReport {review} fromChat close={() => review = undefined}/>{/if}
{#if plan}
  <LaunchForm fromPlan={plan.id} initialScope={plan.answer} featureId={plan.feature_id} close={() => plan = undefined}/>
{/if}
{#if launching?.launch}
  {#key launching.id}
    <LaunchForm {arrived} proposal={{ run: launching.id, value: launching.launch }} close={() => launching = undefined}/>
  {/key}
{/if}

<style>
  .compacted { gap: 6px; margin: 2px 0 10px; padding: 4px 10px; color: var(--dim); border-left: 2px solid var(--line); font-variant-numeric: tabular-nums }
  .compacted.bad { color: var(--amber) }
  .transcript { position: relative; min-height: 0; flex: 1 }
  .lookup { padding: 8px var(--gutter); background: var(--selection); overflow-wrap: anywhere }
  .lookup .dim { margin-left: auto }
  .reply.linked { border-color: var(--accent); scroll-margin-top: 44px }
  .scroll { height: 100%; overflow-y: auto; overflow-anchor: none; padding: 24px var(--gutter) }
  .history { align-self: center; display: grid; justify-items: center; align-content: center; gap: 8px; min-height: 36px }
  .messages { display: flex; flex-direction: column; align-items: flex-start }
  .meta { font-size: 12px; gap: 10px; margin: 20px 0 8px; color: var(--faint); font-variant-numeric: tabular-nums; max-width: 100%; overflow-wrap: anywhere }
  .user { align-self: flex-end; margin-top: 26px; justify-content: flex-end }
  .started { display: inline-flex; align-items: center; gap: 6px; color: var(--soft); font-weight: 560; white-space: nowrap }
  .user:first-child { margin-top: 0 }
  .spec { margin-top: 6px; align-self: flex-end; justify-content: flex-end; max-width: 100% }
  .spec .link { text-align: left; white-space: normal; overflow-wrap: anywhere; max-width: 100% }
  strong { color: var(--soft); font-size: 12px }
  .role { color: var(--blue-text); font: 500 12px var(--mono); letter-spacing: .06em; gap: 6px }
  .reply, .prompt {
    overflow-wrap: anywhere;
    max-width: 94%;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 4px 14px 14px;
    padding: 14px 17px;
    box-shadow: var(--lit), var(--lift-1);
  }
  .prompt {
    white-space: pre-wrap; background: var(--blue-wash); border-color: color-mix(in srgb, var(--blue) 28%, transparent);
    align-self: flex-end; border-radius: 14px 14px 4px 14px; padding: 11px 15px; box-shadow: none;
  }
  .update { margin-top: 8px; padding-block: 9px }
  .woke { align-self: flex-start; width: min(94%, 40rem); margin-top: 6px }
  .receipt, .recovery { white-space: normal; font-size: 11.5px; gap: 8px }
  .receipt { margin-bottom: 4px }
  .receipt time { margin-left: auto }
  .recovery { margin-top: 6px }
  .jobs { display: grid; grid-template-columns: minmax(0,1fr); gap: 5px }
  .jobs button { text-align: left; font-size: 12px; color: var(--soft); border-radius: 8px; padding: 8px; background: var(--well); border: 1px solid var(--line) }
  .jobs button:hover { border-color: var(--blue-edge) }
  .jobs button > :last-child { flex: none }
  .reply { display: grid; grid-template-columns: minmax(0,1fr); gap: 12px }
  .pending { min-width: min(94%, 32rem); margin-top: 18px }
  .pending.waiting { width: min(100%, 42rem); max-width: 100% }
  .current { min-height: 44px; gap: 12px }
  .current :global(.bad) { flex-basis: 100% }
  .progress { white-space: pre-wrap; font-size: 13px }
  .unit { border-left: 2px solid var(--accent); padding-left: 9px }
  .research { display: grid; grid-template-columns: minmax(0,1fr); gap: 6px }
  .summary { border-top: 1px solid var(--line); padding-top: 10px; gap: 12px }
  .latest { position: absolute; bottom: 8px; left: 50%; transform: translateX(-50%); background: var(--raised); border: 1px solid var(--line-2); box-shadow: var(--lit), var(--lift-2); border-radius: 50% }
  @media (max-width: 600px) {
    .reply, .prompt { max-width: 100%; padding: 10px 12px }
    .pending { width: 100% }
    .scroll { padding-top: 14px }
  }
</style>
