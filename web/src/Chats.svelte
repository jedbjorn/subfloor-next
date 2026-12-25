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
  import { active, allRoles, api, message, timestamp, type Role, type Seat } from './api'
  import { modeNames, seatLabel, seatName } from './team'
  import { workspace as ws } from './workspace.svelte'
  import Composer from './Composer.svelte'
  import QuestionPanel from './QuestionPanel.svelte'
  import { projectQuestions } from './questions.svelte'
  import type { Question } from './questions'
  import { pullRequests } from './pullRequests.svelte'
  import Deferred from './Deferred.svelte'
  import RunStatus from './RunStatus.svelte'
  import GitWork from './GitWork.svelte'
  import { Button, QuickIcon, RoleCode, SectionLabel, Segmented, Status, worstGit } from './lib/ui'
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
  let filter = $state<Role | ''>('')
  let selectedRole = $derived(inbox ? filter : ws.role)
  let seats = $derived(ws.project!.seats ?? [])
  // The roster under each role: its seats when it has more than one, or one is draining.
  function roster(role: Role) {
    const own = seats.filter(s => s.role === role)
    return own.length > 1 || own.some(s => s.state === 'draining') ? own : []
  }
  function openSeat(seat: Seat) {
    open(seat.role, ws.data!.conversations.find(t => t.role === seat.role && t.lane === seat.lane)?.id)
  }
  let threads = $derived(ws.data!.conversations.filter(t =>
    (!selectedRole || t.role === selectedRole) && matchesWork(query, t, t.title, t.status, t.kind, t.role, t.preview, t.question)))
  let activeCount = $derived(ws.data!.conversations.filter(t => active(t.status)).length)
  let reviewable = $derived(ws.linkedRuns.filter(r => r.kind !== 'ask'))
  let current = $derived(reviewable.find(r => r.id === ws.route.review))
  let query = $state('')
  let composer = $state<ReturnType<typeof Composer>>()
  // The panel says itself when it goes: a moment after the last answer, or once Undo is over.
  let shown = $state(false)
  let panelOut = $derived(shown && !inbox && !current)
  // A sprint or build that is done but for the person's click counts as waiting for them, like a question.
  let merging = $derived([...ws.data!.sprints, ...ws.data!.mini_sprints].filter(r => r.delivery?.stage === 'merging'))
  $effect(() => {
    ws.receivedAt
    if (merging.length) pullRequests.refresh()
  })
  const waiting = (t: { id: string; question?: string | null; live_question_id?: string | null; open_questions?: number | null }) =>
    questionLabel(t) ?? (merging.some(r => r.conversation_id === t.id && pullRequests.waits(r)) ? 'Ready to merge' : undefined)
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

  function open(role: Role, thread?: string) {
    query = ''
    if (thread) ws.openThread(thread)
    else ws.newChat(role)
  }
</script>

{#snippet seatRows(list: Seat[])}
  {#if list.length}
    <ul class="seats" aria-label="Seats">
      {#each list as seat (seatName(seat))}
        <li>
          <button class={['seat', { draining: seat.state === 'draining' }]} onclick={() => openSeat(seat)}
            aria-pressed={!!ws.thread && ws.thread.role === seat.role && ws.thread.lane === seat.lane}>
            <span class="name">{seatName(seat)}</span>
            {#if seat.state === 'draining'}<Status state="waiting" label="Draining" size="dense" embedded/>
            {:else if seat.busy}<Status state="working" label="Active" size="dense" embedded/>{/if}
          </button>
        </li>
      {/each}
    </ul>
  {/if}
{/snippet}

<WorkspacePage title="Chats" search="Search chats" bind:query panes detail={!inbox}>
  {#snippet info()}
    {#if activeCount}<span class="fact"><Status state="working" size="dense" decorative/>{activeCount} active</span>{/if}
  {/snippet}
  {#snippet actions()}
    <Button aria-label="Background jobs" title="Background jobs" onclick={() => jobs = true}>
      <ListChecks size={16}/> <span class="jobs-title">Jobs</span>
      {#if ws.project!.active_jobs}<span class="mono accent">{ws.project!.active_jobs}</span>{/if}
    </Button>
    <Button variant="primary" onclick={() => ws.askNewChat(selectedRole || 'DEV')}><Plus size={16}/> New chat</Button>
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
        {#if !compact.current}
        <div class="rail">
          <SectionLabel as="h2">Roles</SectionLabel>
          {#each allRoles as role}
            {const Icon = $derived(icons[role])}
            {const list = $derived(ws.data!.conversations.filter(t => t.role === role))}
            {const live = $derived(list.some(t => active(t.status)))}
            <button class={['role', { live }]} aria-pressed={ws.role === role} onclick={() => open(role, list[0]?.id)}>
              <Icon size={15}/>{role}
              {#if !ws.stale && list.some(waiting)}<Status state="you" label={list.some(questionLabel) ? 'Question for you' : 'Ready to merge'} size="dense" embedded/>
              {:else if live}<Status state="working" label="Active" size="dense" embedded/>{/if}
            </button>
            {@render seatRows(roster(role))}
          {/each}
          {#if ws.opsPlace}
            <button class="role ops" aria-label="DevOps" title={opsTitle} onclick={() => ws.devOps()}>
              <Server size={15}/>OPS
            </button>
          {/if}
          <button class="mode" title="Project settings" onclick={() => ws.navigate({ tab: 'Settings' })}>{modeNames[ws.project!.mode]}</button>
        </div>
        {/if}
        <div class="history">
          {#if inbox}
            <div class="roles row" role="group" aria-label="Filter by role">
              <button aria-pressed={!filter} onclick={() => filter = ''}>All</button>
              {#each allRoles as role}
                <button aria-pressed={filter === role} onclick={() => filter = role}>{role}</button>
              {/each}
              {#if ws.opsPlace}
                <button aria-label="DevOps" title={opsTitle} onclick={() => ws.devOps()}>OPS</button>
              {/if}
            </div>
          {:else}
            <div class="pane-bar">
              <SectionLabel as="h2" class="grow">Conversations</SectionLabel>
              <small class="mono dim">{threads.length}</small>
            </div>
          {/if}
          <div class="threads">
            {#if !ws.thread && !inbox && !query}
              <button class="item" aria-current="true" onclick={() => open(ws.role)}>
                <span class="row"><MessagesSquare size={14} class="accent"/> New chat</span>
                <small>Draft · {ws.role}</small>
              </button>
            {/if}
            {#each threads as t (t.id)}
              {const preview = $derived(t.question ?? chatPreview(t.preview))}
              {const began = $derived(startedWith(t.starter))}
              {const settled = $derived(!waiting(t) && runState(t.status) === 'done')}
              {const git = $derived(!!worstGit(gitEntries(t.git, ws.project!.github).map(e => e.state)))}
              <div class={['thread', git && (settled ? 'git' : 'git beside')]}>
              <button class="item" title={t.title} aria-current={!inbox && ws.thread?.id === t.id ? 'true' : undefined}
                onclick={() => open(t.role, t.id)}>
                <span class="row head">
                  {#if began}<QuickIcon name={began.key} size={18}/>{/if}
                  <span class="grow">{t.work_ref ? workLabel(t) : t.title}</span>
                  {#if waiting(t) && !ws.stale}
                    <Status state="you" label={waiting(t)} embedded class={'status ' + t.status}/>
                  {:else if !git || !settled}
                    <RunStatus status={t.status} paused={t.paused} embedded/>
                  {/if}
                </span>
                {#if t.work_ref && !t.work_ref.title.startsWith(t.title)}<span class="dim">Chat · {t.title}</span>{/if}
                {#if t.feature_ref && !t.title.endsWith(featureLabel(t.feature_ref))}<span class="dim">{featureLabel(t.feature_ref)}</span>{/if}
                <small class="row">
                  {#if inbox || seatLabel(ws.project!, t.role, t.lane) !== t.role}<RoleCode live code={seatLabel(ws.project!, t.role, t.lane)}/>{/if}
                  {#if !t.work_ref}<span>{t.setup ? 'Setup' : t.kind}</span>{/if}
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
              <p class="hint">{query ? 'No matching conversations.' : selectedRole ? 'No chats with ' + selectedRole + ' yet.' : 'Start a chat to see activity here.'}</p>
            {/each}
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
            <RoleCode live code={ws.thread ? seatLabel(ws.project!, ws.thread.role, ws.thread.lane) : ws.role}/>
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
          {#key ws.thread?.id ?? (ws.role + '/' + (ws.route.context ?? ''))}
            <Composer bind:this={composer}/>
          {/key}
        {/if}
      </section>
      {#if !current}
        {#key ws.project!.id + '/' + (ws.thread?.id ?? ws.role)}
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
  /* The role rail: one step darker than the page, codes in mono, the chosen role raised. */
  .rail { flex: 0 0 var(--role-width); padding: 0 8px; overflow-y: auto; background: var(--rail); border-right: 1px solid var(--line) }
  .rail :global(h2.eyebrow) { min-height: var(--pane-bar-height); display: flex; align-items: center; padding-left: 10px }
  .role {
    position: relative;
    flex: none;
    height: 38px;
    padding: 0 10px;
    justify-content: flex-start;
    gap: 9px;
    border-radius: 9px;
    font: 500 12px/1 var(--mono);
    letter-spacing: .06em;
    color: var(--dim);
    margin-bottom: 4px;
  }
  .role :global(.lucide) { color: var(--faint) }
  .role:hover { color: var(--ink) }
  .ops { margin-top: 9px }
  .ops::after { content: ""; position: absolute; left: 2px; right: 2px; top: -7px; height: 1px; background: var(--line) }
  .role[aria-pressed=true] { color: var(--blue-text); background: var(--raised); box-shadow: var(--lit), var(--lift-1) }
  .role[aria-pressed=true] :global(.lucide) { color: var(--blue-text) }
  /* A role with work in hand: the lit edge. */
  .role.live::before { content: ""; position: absolute; left: 0; top: 9px; bottom: 9px; width: 3px; border-radius: 0 2px 2px 0; background: var(--sunset) }
  /* The rail is narrow: its one status is the small size and sits a little into the row. */
  .role :global(.st), .role :global(.sig) { margin-left: auto; position: relative; left: -4px; --st: 14px; --sg: 14px; --pad: 3px }
  /* A role's seats, under it: DEV 1, DEV 2. A draining seat is set back and finishes its work. */
  .seats { list-style: none; margin: -2px 0 6px; padding: 0 0 0 14px; display: grid; gap: 2px }
  .seat {
    position: relative; width: 100%; height: 26px; padding: 0 8px; justify-content: flex-start; gap: 6px;
    border-radius: 7px; font: 500 11px/1 var(--mono); letter-spacing: .06em; color: var(--faint);
  }
  .seat:hover { color: var(--ink) }
  .seat[aria-pressed=true] { color: var(--blue-text) }
  .seat.draining { font-style: italic }
  .seat :global(.st), .seat :global(.sig) { margin-left: auto; --st: 12px; --sg: 12px; --pad: 2px }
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
  .roles { padding: 10px var(--gutter); border-bottom: 1px solid var(--line) }
  .roles button { font: 500 12px var(--mono); letter-spacing: .06em; color: var(--dim); padding: 8px 0; flex: 1; border-radius: 9px }
  .roles button[aria-pressed=true] { color: var(--blue-text); background: var(--raised); box-shadow: var(--lit), var(--lift-1) }
  .preview { font-size: 12.5px; color: var(--dim); font-weight: 400; display: -webkit-box; line-clamp: 2; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere }
  .preview.question { color: var(--accent) }
  .question :global(svg) { margin-right: 5px; vertical-align: -2px }
  @media (max-width: 860px) {
    /* A phone keyboard can leave just a few hundred pixels. Keep the
       title and scope scrollable together, with room below to reply. */
    .chat-info { max-height: max(var(--pane-bar-height), calc(100% - 204px)); overflow-y: auto }
    .chatbar { padding: 6px var(--gutter) 6px 6px; gap: 7px }
    .threads { padding: 0 }
    .item, .item[aria-current] { padding: 14px var(--gutter); margin: 0; border: 0; border-bottom: 1px solid var(--line); border-radius: 0; gap: 6px; font-size: 14px; font-weight: 560; box-shadow: none }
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
