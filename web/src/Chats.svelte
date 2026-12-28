<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import { compact } from './viewport.svelte'
  import { chatPreview } from './search'
  import { matchesWork, workLabel } from './delivery'
  import { featureLabel } from './references'
  import WorkspacePage from './WorkspacePage.svelte'
  import SquareTerminal from '@lucide/svelte/icons/square-terminal'
  import ClipboardList from '@lucide/svelte/icons/clipboard-list'
  import ScanSearch from '@lucide/svelte/icons/scan-search'
  import Shield from '@lucide/svelte/icons/shield'
  import Server from '@lucide/svelte/icons/server'
  import GitCompare from '@lucide/svelte/icons/git-compare'
  import { active, api, message, timestamp } from './api'
  import { agentState as readAgent, modeNames, roster, sameAgent, seatLabel, subagentCount, type Agent, type Ripple as Glow } from './team'
  import { attention as activity } from './attention.svelte'
  import { agentHistory } from './agentHistory.svelte'
  import { workspace as ws } from './workspace.svelte'
  import Composer from './Composer.svelte'
  import QuestionPanel from './QuestionPanel.svelte'
  import { projectQuestions } from './questions.svelte'
  import type { Question } from './questions'
  import { pullRequests } from './pullRequests.svelte'
  import Deferred from './Deferred.svelte'
  import RunStatus from './RunStatus.svelte'
  import ActivityMark from './ActivityMark.svelte'
  import { describe, stagedWork } from './activitySignals'
  import GitWork from './GitWork.svelte'
  import { Button, QuickIcon, Ripple, RoleCode, SectionLabel, Segmented, Status, worstGit } from './lib/ui'
  import { gitEntries } from './gitWork'
  import { questionLabel, runState } from './statusMap'
  import { startedWith } from './starters'
  import { counted } from './attach.svelte'
  import JobPanel from './JobPanel.svelte'
  import ReleaseLine from './ReleaseLine.svelte'
  import ListChecks from '@lucide/svelte/icons/list-checks'

  let jobs = $state(false)

  const icons = { DEV: SquareTerminal, PLN: ClipboardList, REV: ScanSearch, ADM: Shield }
  let inbox = $derived(compact.current && !!ws.route.inbox)
  let opsTitle = $derived('DevOps · ' + (ws.opsPlace === 'server' ? 'Manage server machines' : 'This project’s machines'))
  const groups = [
    { role: 'PLN', title: 'Planners' }, { role: 'DEV', title: 'Developers' },
    { role: 'REV', title: 'Reviewers' }, { role: 'ADM', title: '' },
  ] as const
  let seats = $derived(ws.project!.seats ?? [])
  let directory = $derived(ws.data!.agent_history ?? [])
  let agents = $derived(groups.flatMap(g => roster(g.role, seats, directory)))
  // On a phone the inbox is a preview until the person enters a chat.
  let filter = $state<Agent>()
  let selected = $derived(agents.find(a => sameAgent(a, inbox && filter ? filter : ws))
    ?? { role: ws.role, lane: ws.lane, state: ws.available ? 'open' : 'former' } as Agent)
  let selectedHistory = $derived(directory.find(h => sameAgent(h, selected)))
  let selectedCode = $derived(seatLabel(ws.project!, selected.role, selected.lane))
  const history = agentHistory(() => ws.project!.id, () => selected,
    () => ws.data!.conversations, () => selectedHistory, () => ws.receivedAt)
  let query = $state('')
  let threads = $derived(history.threads.filter(t =>
    matchesWork(query, t, t.title, t.status, t.kind, selectedCode, t.preview, t.question)))
  let activeCount = $derived(ws.data!.conversations.filter(t => active(t.status)).length)
  let reviewable = $derived(ws.linkedRuns.filter(r => r.kind !== 'ask'))
  let current = $derived(reviewable.find(r => r.id === ws.route.review))
  let composer = $state<ReturnType<typeof Composer>>()
  // The panel says itself when it goes: a moment after the last answer, or once Undo is over.
  let shown = $state(false)
  let panelOut = $derived(shown && !inbox && !current)
  // Keep the full transcript's pull request details up to date too.
  let merging = $derived([...ws.data!.sprints, ...ws.data!.mini_sprints].filter(r => r.delivery?.stage === 'merging'))
  $effect(() => {
    ws.receivedAt
    if (merging.length) pullRequests.refresh()
  })
  // Recent failures are the ones the project list counts.
  let issues = $derived(activity.activity[ws.project!.id]?.failed?.items ?? [])
  const agentState = (data: NonNullable<typeof ws.data>, role: Agent['role'], lane?: number) => readAgent(data, role, lane, issues)
  function capacity(role: Agent['role']) {
    const open = seats.filter(s => s.role === role && s.state === 'open')
    return open.filter(s => agentState(ws.data!, role, s.lane).available).length + '/' + open.length + ' free'
  }
  type Assignment = ReturnType<typeof agentState>
  function requestLabel(state: Assignment) {
    if (!state.request) return ''
    const chat = ws.data!.conversations.find(t => t.id === state.request?.conversation_id)
    return (chat && questionLabel(chat)) ?? describe('needs', { detail: state.request.kind })
  }
  function markLabel(state: Assignment) {
    if (state.request) return requestLabel(state)
    if (state.results) return state.results > 1 ? state.results + ' new results' : 'New result'
    if (state.paused) return 'Paused'
    if (state.work) return describe('running', { detail: state.work.kind, stage: state.work.stage })
    return ''
  }
  // An agent's card: a glow behind its icon for what it is doing, one sign at the right for
  // what wants the person. The words come on hover, keyboard focus or touch.
  const glows: Record<Glow, { tone: 'sky' | 'sea' | 'amber' | 'grey'; live: boolean }> = {
    working: { tone: 'sky', live: true }, busy: { tone: 'sea', live: true }, queued: { tone: 'amber', live: false },
    paused: { tone: 'grey', live: false }, draining: { tone: 'grey', live: true },
  }
  function signLabel(state: Assignment) {
    // A waiting request comes first, so the sign beside it is its own, also when it says blocked.
    if (state.request) return requestLabel(state)
    if (state.mark === 'blocked') return 'Blocked'
    if (state.mark === 'failed') return 'Failed'
    return state.results > 1 ? state.results + ' new results' : 'New result'
  }
  /** The card in words: the agent, its state and its sign, then the work and the chat that wants a look. */
  function cardLines(agent: Agent, state: Assignment) {
    const sign = ws.stale || !state.mark ? '' : signLabel(state)
    const work = [state.work && stagedWork(state.work.kind), state.detail].filter(Boolean).join(' · ')
      || (state.draining ? 'Finishing existing work' : state.busy ? 'Occupied by another member' : '')
    const chat = ws.stale ? undefined : state.request ? state.request
      : state.mark === 'result' ? state.result : state.stop && { conversation_id: state.stop.id, title: state.stop.title }
    const other = chat && chat.conversation_id !== (state.work ?? state.next ?? state.pause)?.conversation_id ? chat.title : ''
    return [[seatLabel(ws.project!, agent.role, agent.lane), state.label, sign].filter(Boolean).join(' · '), work, other].filter(Boolean)
  }
  let tip = $state<{ agent: Agent; anchor: HTMLElement }>()
  let tipTimer: ReturnType<typeof setTimeout> | undefined
  // A finger has no hover: its tap shows the words.
  let tapped = false
  function hideTip() {
    clearTimeout(tipTimer)
    tip = undefined
  }
  function showTip(agent: Agent, anchor: HTMLElement) {
    clearTimeout(tipTimer)
    tip = { agent, anchor }
  }
  function waitTip(event: PointerEvent, agent: Agent) {
    if (event.pointerType !== 'mouse') return
    const anchor = event.currentTarget as HTMLElement
    hideTip()
    tipTimer = setTimeout(() => showTip(agent, anchor), 2000)
  }
  /** Beside the card, inside the window. Where there is no room beside it, as on a phone, under it. */
  function placeTip(node: HTMLElement) {
    const anchor = tip!.anchor
    const place = () => {
      const card = anchor.getBoundingClientRect()
      const beside = card.right + 8 + node.offsetWidth <= innerWidth - 6
      node.style.left = Math.max(6, Math.min(innerWidth - node.offsetWidth - 6, beside ? card.right + 8 : card.left)) + 'px'
      node.style.top = Math.max(4, Math.min(innerHeight - node.offsetHeight - 6, beside ? card.top : card.bottom + 6)) + 'px'
    }
    // The words follow their card when its list scrolls, as when the keyboard brings it into view.
    // A scroll elsewhere, such as a growing transcript, does not concern them.
    const scrolled = (event: Event) => { if ((event.target as Node).contains(anchor)) place() }
    place()
    document.addEventListener('scroll', scrolled, true)
    return () => document.removeEventListener('scroll', scrolled, true)
  }
  $effect(() => {
    if (!tip) return
    const key = (event: KeyboardEvent) => { if (event.key === 'Escape') hideTip() }
    document.addEventListener('pointerdown', hideTip, true)
    document.addEventListener('keydown', key, true)
    return () => {
      document.removeEventListener('pointerdown', hideTip, true)
      document.removeEventListener('keydown', key, true)
    }
  })
  $effect(() => () => clearTimeout(tipTimer))
  let status = $derived(agentState(ws.data!, selected.role, selected.lane))
  let task = $derived(status.work ?? status.next ?? status.pause)
  let attention = $derived(ws.stale ? undefined : status.request)
  function openAsker(q: Question) {
    if (compact.current) projectQuestions.fold(ws.role)
    ws.openThread(q.conversation_id!)
  }
  let featureId = $derived(ws.thread ? ws.runs.at(-1)?.feature_id : ws.route.context)
  let feature = $derived(ws.plan.features.find(f => f.id === featureId))
  let title = $derived(current ? 'Run history' : ws.thread?.work_ref ? workLabel(ws.thread) : ws.thread?.title ?? 'New chat')

  let start = $derived(current ? undefined : startedWith(ws.thread?.starter))
  let closing = $state(false)
  let closeError = $state<{ chat: string; text: string }>()
  async function closeChat() {
    const chat = ws.thread!.id
    closing = true
    closeError = undefined
    try {
      await api('/conversations/' + chat + '/close', {})
      await ws.refresh()
    } catch (e) { closeError = { chat, text: message(e) } } finally { closing = false }
  }

  function openSeat(agent: Agent) {
    query = ''
    if (inbox) {
      filter = agent
      return
    }
    const group = directory.find(h => sameAgent(agent, h))
    const thread = group?.current ?? group?.latest ?? ws.data!.conversations.find(t => sameAgent(agent, t))?.id
    if (thread) ws.openThread(thread)
    else ws.selectEmpty(agent.role, agent.lane)
  }
  function newChat() {
    const { role, lane } = selected
    query = ''
    filter = undefined
    ws.askNewChat(role, undefined, lane)
  }
  function open(thread: string) {
    query = ''
    filter = undefined
    ws.openThread(thread)
  }
</script>

{#snippet agentRows()}
  {#each groups as group}
    {const Icon = $derived(icons[group.role])}
    {const rows = $derived(agents.filter(a => a.role === group.role))}
    <div class={['agent-group', { admin: group.role === 'ADM' }]}>
      {#if group.title}
        <h3>{group.title}
          <span class="capacity">{capacity(group.role)}</span>
        </h3>
      {/if}
      {#each rows as agent (agent.lane)}
        {const state = $derived(agentState(ws.data!, agent.role, agent.lane))}
        {const glow = $derived(ws.stale || !state.ripple ? undefined : glows[state.ripple])}
        {const mark = $derived(ws.stale ? undefined : state.mark)}
        <button class={['seat', { draining: agent.state === 'draining' }]}
          data-activity={ws.stale ? undefined : state.signal} data-ripple={glow && state.ripple}
          aria-pressed={sameAgent(agent, selected)} aria-label={cardLines(agent, state).join('\n')}
          onclick={e => { openSeat(agent); if (tapped) showTip(agent, e.currentTarget); tapped = false }}
          onpointerenter={e => waitTip(e, agent)} onpointerleave={hideTip} onblur={hideTip}
          onpointerdown={e => { hideTip(); tapped = e.pointerType !== 'mouse' }}
          onfocus={e => { if (e.currentTarget.matches(':focus-visible')) showTip(agent, e.currentTarget) }}>
          {#if glow}<Ripple {...glow}/>{/if}
          <Icon size={15}/>
          <span class="name">{seatLabel(ws.project!, agent.role, agent.lane)}</span>
          {#if mark}<ActivityMark state={mark} label={signLabel(state)} hint={false}/>{/if}
        </button>
      {/each}
    </div>
  {/each}
  {#if ws.opsPlace}
    <button class="seat ops" aria-label="DevOps" title={opsTitle} onclick={() => ws.devOps()}>
      <Server size={15}/>OPS
    </button>
  {/if}
{/snippet}

{#if tip}
  {const lines = $derived(cardLines(tip.agent, agentState(ws.data!, tip.agent.role, tip.agent.lane)))}
  {#key lines.join()}
    <div class="seat-tip" role="tooltip" {@attach placeTip}>{#each lines as line}<div>{line}</div>{/each}</div>
  {/key}
{/if}

<WorkspacePage title="Chats" search="Search chats" bind:query panes detail={!inbox}>
  {#snippet info()}
    {#if activeCount}<span class="fact"><Status state="working" size="dense" decorative/>{activeCount} active</span>{/if}
  {/snippet}
  {#snippet actions()}
    <Button aria-label="Background jobs" title="Background jobs" onclick={() => jobs = true}>
      <ListChecks size={16}/> <span class="jobs-title">Jobs</span>
      {#if ws.project!.active_jobs}<span class="mono accent">{ws.project!.active_jobs}</span>{/if}
    </Button>
    <Button variant="primary" disabled={selected.state !== 'open'} onclick={newChat}><Plus size={16}/> New chat</Button>
  {/snippet}
  {#if ws.syncMessage}
    <div class="sync-notice row small warn" role="status">
      {ws.syncMessage}<button class="link" onclick={() => ws.refresh()}>Refresh</button>
    </div>
  {/if}
  <ReleaseLine/>
  <div class={['split-view', { asks: panelOut }]}>
    {#if !compact.current || inbox}
      <aside class="sidebar" aria-label="Conversation history">
        {#if inbox}
          <div class="roles" role="group" aria-label="Filter by role">{@render agentRows()}</div>
        {:else}
          <div class="rail">
            <SectionLabel as="h2">Agents</SectionLabel>
            {@render agentRows()}
            <button class="mode" title="Project settings" onclick={() => ws.navigate({ tab: 'Settings' })}>{modeNames[ws.project!.mode]}</button>
          </div>
        {/if}
        <div class="history">
          <div class="pane-bar">
            <SectionLabel as="h2" class="grow">{selectedCode} history</SectionLabel>
            <small class="mono dim">{query ? threads.length : history.total}</small>
          </div>
          <div class="threads">
            {#if !ws.thread && !inbox && !query}
              <button class="item" aria-current="true" onclick={newChat}>
                <span class="row"><MessagesSquare size={14} class="accent"/> New chat</span>
                <small>Draft · {selectedCode}</small>
              </button>
            {/if}
            {#each threads as t (t.id)}
              {const preview = $derived(t.question ?? chatPreview(t.preview))}
              {const began = $derived(startedWith(t.starter))}
              {const facts = $derived(ws.stale ? [] : t.activity ?? [])}
              {const signal = $derived(facts[0])}
              {const question = $derived(questionLabel(t))}
              {const settled = $derived(!signal && !question && runState(t.status) === 'done')}
              {const git = $derived(!!worstGit(gitEntries(t.git, ws.project!.github).map(e => e.state)))}
              <div class={['thread', git && (settled ? 'git' : 'git beside')]} data-chat={t.id} {@attach history.watch}>
              <button class="item" title={t.title} aria-current={!inbox && ws.thread?.id === t.id ? 'true' : undefined}
                onclick={() => open(t.id)}>
                <span class="row head">
                  {#if began}<QuickIcon name={began.key} size={18}/>{/if}
                  <span class="grow">{t.work_ref ? workLabel(t) : t.title}</span>
                  {#if question && !ws.stale}
                    <Status state="you" label={question} embedded class={'status ' + t.status}/>
                  {:else if signal}
                    <ActivityMark state={signal.state} label={describe(signal.state, signal)}/>
                  {:else if !git || !settled}
                    <RunStatus status={t.status} paused={t.paused} embedded/>
                  {/if}
                </span>
                {#if facts.length}
                  <span class="chat-activity">
                    {#each facts as item (item.state)}
                      <span data-activity={item.state}>{describe(item.state, item, item.role !== t.role || item.lane !== (t.lane ?? undefined))}
                        {#if item.count > 1} × {item.count}{/if}</span>
                    {/each}
                  </span>
                {/if}
                {#if t.work_ref && !t.work_ref.title.startsWith(t.title)}<span class="dim">Chat · {t.title}</span>{/if}
                {#if t.feature_ref && !t.title.endsWith(featureLabel(t.feature_ref))}<span class="dim">{featureLabel(t.feature_ref)}</span>{/if}
                <small class="row wrap">
                  {#if inbox || seatLabel(ws.project!, t.role, t.lane) !== t.role}<RoleCode live code={seatLabel(ws.project!, t.role, t.lane)}/>{/if}
                  {#if !t.work_ref}<span>{t.setup ? 'Setup' : t.kind}</span>{/if}
                  {#if t.subagents}<span>{subagentCount(t.subagents)}</span>{/if}
                  {#if selectedHistory?.current === t.id}<span class="current">Current</span>{/if}
                  {#if t.closed_at}<span>Closed</span>{/if}
                  <time title={timestamp(t.updated_at, true)}>{timestamp(t.updated_at)}</time>
                </small>
                {#if preview && (inbox || t.question)}
                  <span class={['preview', {question: !!t.question}]}>
                    {#if t.question}<MessageCircleQuestionMark size={14}/>{/if}{preview}
                  </span>
                {/if}
              </button>
              {#if git}<GitWork git={t.git} project={ws.project!} conversation={t.id} class="at-status"/>{/if}
              </div>
            {:else}
              {#if !history.loading}
                <p class="hint">{query ? 'No matching conversations.' : 'No chats with ' + selectedCode + ' yet.'}</p>
              {/if}
            {/each}
            {#if history.error}<p class="small alert" role="alert">{history.error}</p>{/if}
            {#if history.hasMore}
              <button class="link older" disabled={history.loading} onclick={history.more}>{history.loading ? 'Loading…' : 'Load older conversations'}</button>
            {/if}
          </div>
        </div>
      </aside>
    {/if}
    {#if !inbox}
      <section>
        <div class="chat-info">
          <div class={['pane-bar chatbar', {assignment: !!ws.thread?.work_ref && !current}]}>
            {#if compact.current}
              <button class="icon" aria-label="Back to chats" onclick={() => ws.showInbox()}><ArrowLeft size={18}/></button>
            {/if}
            <RoleCode live code={selectedCode}/>
            <span class="sep">/</span>
            {#if start}<QuickIcon name={start.key} size={20}/>{/if}
            <h3 class="grow">{title}</h3>
            {#if reviewable.length}
              <Segmented label="Conversation view">
                <button aria-pressed={!current} aria-label="Chat" onclick={() => ws.navigate({ review: undefined })}>
                  <MessagesSquare size={14}/><span>Chat</span>
                </button>
                <button aria-pressed={!!current} aria-label="Review" onclick={() => ws.navigate({ review: reviewable.at(-1)?.id })}>
                  <GitCompare size={14}/><span>Review</span>
                </button>
              </Segmented>
            {:else}
              <span class="target truncate" title={'Dev target · ' + ws.project!.dev}>{ws.project!.dev}</span>
            {/if}
            {#if ws.thread && !ws.thread.closed_at && !current && !active(ws.thread.status)}
              {const added = $derived(counted(ws.thread.pictures, ws.thread.files))}
              <Button variant="quiet" size="sm" class="close-chat" disabled={closing || ws.stale} onclick={closeChat}
                title={added ? 'Closing deletes ' + added : 'Close this chat'}>Close chat</Button>
            {/if}
          </div>
          {#if compact.current && selected.role !== 'ADM'}
            <div class={['agent-summary', { striped: !ws.stale && status.stripe }]}
              data-activity={ws.stale ? undefined : status.signal}>
              <div class="row">
                {#if status.signal && !ws.stale}<ActivityMark state={status.signal} label={markLabel(status)} dense/>{/if}
                <span class="grow">{status.label}</span><span>{capacity(selected.role)}</span>
              </div>
              {#if task && task.conversation_id !== ws.thread?.id}
                <button class="link truncate" onclick={() => open(task!.conversation_id)}>{status.detail}</button>
              {/if}
              {#if attention}
                <button class="link truncate attention" onclick={() => open(attention!.conversation_id)}>{requestLabel(status)} · {attention.title}</button>
              {:else if !ws.stale && status.result}
                <button class="link truncate good" onclick={() => open(status.result!.conversation_id)}>New result · {status.result.title}</button>
              {/if}
            </div>
          {/if}
          {#if closeError?.chat === ws.thread?.id && closeError}<p class="alert small" role="alert">{closeError.text}</p>{/if}
          {#if feature && !current}
            <div class="feature row">
              <button class="link" onclick={() => ws.navigate({tab:'Roadmap',feature:feature?.id,stream:undefined})}>
                <ClipboardList size={14}/><span>{featureLabel(feature)}</span>
              </button>
              <span class="grow"></span>
              <small class="dim">Current scope</small>
              {#if !ws.thread && !inbox && !query}<button class="link" onclick={() => ws.navigate({ context: undefined })}>Detach</button>{/if}
            </div>
          {/if}
        </div>
        {#if current}
          <Deferred label="review" load={() => import('./Review.svelte')}>
            {#snippet children(Review)}<Review run={current} runs={reviewable}/>{/snippet}
          </Deferred>
        {:else}
          {#key ws.thread?.id ?? (selectedCode + '/' + (ws.route.context ?? ''))}
            <Composer bind:this={composer}/>
          {/key}
        {/if}
      </section>
      {#if !current}
        {#key ws.project!.id + '/' + (ws.thread?.id ?? selectedCode)}
          <QuestionPanel bind:shown questions={projectQuestions} role={ws.role} conversation={ws.thread?.id}
            code={ws.thread && seatLabel(ws.project!, ws.thread.role, ws.thread.lane)} working={active(ws.runs.at(-1)?.status)}
            discuss={q => composer?.discuss(q)} move={text => composer?.move(text)} openChat={openAsker}/>
        {/key}
      {/if}
    {/if}
  </div>
</WorkspacePage>
{#if jobs}<JobPanel close={() => jobs = false}/>{/if}

<style>
  @media (max-width: 380px) { .jobs-title { display: none } }
  /* The questions of this chat are a third column; without room for three they take the list's. */
  .split-view { grid-template-columns: var(--sidebar-width) minmax(0, 1fr) auto; position: relative }
  @media (max-width: 1180px) and (min-width: 861px) {
    .split-view.asks { grid-template-columns: var(--role-width) minmax(0, 1fr) auto }
    .asks .history { display: none }
  }
  @media (max-width: 860px) { .split-view { grid-template-columns: minmax(0, 1fr) } }
  .feature { padding: 8px var(--gutter); border-bottom: 1px solid var(--line); background: var(--selection); max-height: 18dvh; overflow-y: auto }
  .feature .link { flex-shrink: 1; text-align: left; white-space: normal; overflow-wrap: anywhere }
  .feature small { flex: none }
  aside { display: flex }
  .rail, .history, section { display: flex; flex-direction: column; min-width: 0; min-height: 0 }
  .rail { flex: 0 0 var(--role-width); padding: 0 9px; overflow-y: auto; background: var(--rail); border-right: 1px solid var(--line) }
  /* On a touch screen and in a window as narrow as a phone the project rail lies over the edge instead of beside it. */
  @media (pointer: coarse), (max-width: 600px) { .rail { padding-left: 15px } }
  .rail :global(h2.eyebrow) { min-height: var(--pane-bar-height); display: flex; align-items: center; padding-left: 9px }
  .agent-group { display: grid; grid-template-columns: minmax(0,1fr); gap: 2px; padding: 0 0 14px }
  .agent-group h3 { display: flex; justify-content: space-between; flex-wrap: wrap; gap: 0 3px; margin: 0; padding: 0 1px 5px; font-size: 11.5px; font-weight: 560; line-height: 1.4; color: var(--dim) }
  /* Every card is 40 px: the glow behind the icon and one sign at the right say the rest. */
  .seat {
    position: relative; width: 100%; height: 40px; padding: 0 9px; justify-content: flex-start;
    gap: 10px; border: 1px solid transparent; border-radius: 9px;
    font: 600 12px/1.3 var(--mono); letter-spacing: .04em; color: var(--dim);
  }
  .seat > :global(:not(.sf-ripple)) { position: relative }
  /* As approved: a card without a glow sits 10 px in, so the agents at work stand out to the left. */
  .rail .seat:not([data-ripple]) { padding-left: 19px }
  .seat > :global(.lucide) { color: var(--faint); flex: none }
  .name { text-align: left; min-width: 0; white-space: nowrap }
  .capacity { font-weight: 400; white-space: nowrap }
  .seat-tip {
    position: fixed; z-index: 30; max-width: min(310px, 90vw); padding: 11px 15px; border-radius: 9px; pointer-events: none;
    background: var(--ink); color: var(--panel); box-shadow: var(--lift-2); font-size: 13px; line-height: 1.48; overflow-wrap: anywhere;
  }
  .agent-summary { padding: 4px var(--gutter); font-size: 12px; line-height: 1.4; color: var(--dim); border-bottom: 1px solid var(--line) }
  .agent-summary button { display: block; max-width: 100%; text-align: left; font-size: inherit; padding: 3px 0 }
  .agent-summary .attention { color: var(--accent) }
  .seat:hover { color: var(--ink); border-color: var(--line-2) }
  .seat[aria-pressed=true] {
    color: var(--ink); background: var(--raised); border-color: var(--line-2);
    font-weight: 650; box-shadow: var(--lit), var(--lift-1); transform: translateY(-1px);
  }
  .seat[aria-pressed=true] > :global(.lucide) { color: var(--blue-text) }
  .seat[data-ripple] > :global(.lucide) { color: var(--ink) }
  [data-activity=needs] { --tint: var(--amber) }
  [data-activity=result] { --tint: var(--ok) }
  [data-activity=paused] { --tint: var(--purple-text) }
  [data-activity=running] { --tint: var(--blue-text) }
  .agent-summary[data-activity] { background: color-mix(in srgb, var(--tint) 10%, var(--rail)) }
  .striped { position: relative }
  .striped::before {
    content: ''; position: absolute; width: 3px; border-radius: 2px; background: var(--indigo);
    inset: 5px auto 5px 0;
  }
  .chat-activity { display: flex; flex-wrap: wrap; column-gap: 8px; font-size: 12px; font-weight: 500; overflow-wrap: anywhere }
  .chat-activity span { color: var(--tint, var(--dim)) }
  .rail .admin { border-top: 1px solid var(--line); padding-block: 8px 4px }
  .rail .ops { margin-bottom: 12px }
  .mode { text-transform: uppercase; letter-spacing: .14em; color: var(--faint); font-size: 10px; font-weight: 600; padding: 14px; margin-top: auto; border-top: 1px solid var(--line) }
  .mode:hover { color: var(--blue-text) }
  .history { flex: 1; background: var(--bg) }
  .history .pane-bar { background: inherit; padding-inline: 18px; border-bottom-color: transparent }
  .threads { min-height: 0; overflow-y: auto; padding: 0 12px 12px }
  .item {
    overflow-wrap: anywhere;
    width: 100%;
    margin-bottom: 6px;
    padding: 12px 14px;
    display: grid;
    grid-template-columns: minmax(0,1fr);
    gap: 5px;
    text-align: left;
    border: 1px solid transparent;
    border-radius: 11px;
    font-size: 14px;
    line-height: 1.35;
    font-weight: 500;
    letter-spacing: -.005em;
    color: var(--dim);
  }
  .item:hover { color: var(--ink) }
  .item[aria-current] { border-color: var(--line); background: var(--panel); color: var(--ink); font-weight: 560; box-shadow: var(--lit), var(--lift-1) }
  .item small { font-size: 12px; color: var(--faint); font-weight: 400; text-transform: capitalize; font-variant-numeric: tabular-nums; letter-spacing: 0 }
  .item time { margin-left: auto; text-transform: none }
  .head { align-items: flex-start; gap: 10px }
  .head :global(.st), .head :global(.sig) { margin-top: 2px }
  .head :global(.qi) { margin: 1px -3px 0 0 }
  .chatbar :global(.qi) { margin-right: -3px }
  .chatbar :global(.close-chat) { flex: none }
  /* The Git icon of a chat whose work reached GitHub, in the place of its settled check. It lies over
     the row, which leaves room for it: a control inside another is out of reach for a keyboard. */
  .thread { position: relative; --at: 13px; --end: 12px }
  .thread.git .head { padding-right: 26px }
  .thread.beside .head { padding-right: 0 }
  .thread.beside .head > .grow { padding-right: 24px }
  .thread :global(.at-status) { position: absolute; top: var(--at); right: var(--end) }
  .thread.beside :global(.at-status) { right: calc(var(--end) + 28px) }
  .hint { margin: 18px 10px; font-size: 12px; line-height: 1.65; color: var(--faint) }
  section { flex: 1 }
  .chat-info { flex: none }
  .chatbar { gap: 11px }
  .chatbar h3 { font-size: 15px; font-weight: 600; letter-spacing: -.01em; overflow-wrap: anywhere; max-height: 16dvh; overflow-y: auto }
  .sep { color: var(--line-2) }
  .mono { font-size: 12.5px; font-weight: 500; letter-spacing: .06em }
  .target { color: var(--dim); font-size: 12px; max-width: 30% }
  .item .current { font-size: 11px; font-weight: 600; color: var(--blue-text) }
  .older { display: block; margin: 14px auto; font-size: 13px }
  .roles { display: flex; flex-wrap: wrap; align-items: end; gap: 9px 14px; background: var(--rail);
    padding: 10px var(--gutter); border-bottom: 1px solid var(--line); max-height: 38dvh; overflow-y: auto }
  .roles .agent-group { display: flex; flex-wrap: wrap; gap: 4px; padding: 0 }
  .roles h3 { flex: 0 0 100%; padding: 0 2px }
  .roles .seat { width: auto; max-width: 128px }
  .preview { font-size: 12.5px; color: var(--dim); font-weight: 400; display: -webkit-box; line-clamp: 2; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere }
  .preview.question { color: var(--accent) }
  .question :global(svg) { margin-right: 5px; vertical-align: -2px }
  @media (max-width: 860px) {
    /* A phone keyboard can leave just a few hundred pixels. Keep the
       title and scope scrollable together, with room below to reply. */
    .chat-info { max-height: max(var(--pane-bar-height), calc(100% - 204px)); overflow-y: auto }
    .chatbar { padding: 6px var(--gutter) 6px 6px; gap: 7px }
    aside { flex-direction: column }
    .threads { padding: 0 }
    .item, .item[aria-current] { padding: 14px var(--gutter); margin: 0; border: 0; border-bottom: 1px solid var(--line); border-radius: 0; gap: 6px; font-size: 14px; font-weight: 560; box-shadow: none }
    .item[aria-current] { box-shadow: inset 3px 0 var(--blue-text) }
    .item small { order: -1 }
    .thread { --at: 35px; --end: calc(var(--gutter) - 2px) }
  }
  @media (max-width: 600px) {
    .chatbar :global(.segments span), .feature small { display: none }
    .assignment { flex-wrap: wrap; row-gap: 3px }
    .assignment .sep { display: none }
    .assignment :global(.segments) { margin-left: auto }
    .assignment h3 { order: 1; flex-basis: 100%; padding-left: 8px; max-height: 23dvh }
  }
</style>
