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
  import { active, roles, timestamp, type Role } from './api'
  import { workspace as ws } from './workspace.svelte'
  import Composer from './Composer.svelte'
  import Deferred from './Deferred.svelte'
  import RunStatus from './RunStatus.svelte'
  import { Status } from './lib/ui'
  import { questionLabel } from './statusMap'
  import JobPanel from './JobPanel.svelte'
  import ListChecks from '@lucide/svelte/icons/list-checks'

  let jobs = $state(false)

  const icons = { DEV: SquareTerminal, PLN: ClipboardList, REV: ScanSearch, ADM: Shield }
  let inbox = $derived(compact.current && !!ws.route.inbox)
  let filter = $state<Role | ''>('')
  let selectedRole = $derived(inbox ? filter : ws.role)
  let roleList = $derived(roles(ws.project!.mode))
  let unavailable = $derived(ws.route.draft && !roleList.includes(ws.route.draft))
  let threads = $derived(ws.data!.conversations.filter(t =>
    (!selectedRole || t.role === selectedRole) && matchesWork(query, t, t.title, t.status, t.kind, t.role, t.preview, t.question)))
  let activeCount = $derived(ws.data!.conversations.filter(t => active(t.status)).length)
  let reviewable = $derived(ws.linkedRuns.filter(r => r.kind !== 'ask'))
  let current = $derived(reviewable.find(r => r.id === ws.route.review))
  let query = $state('')
  let featureId = $derived(ws.thread ? ws.runs.at(-1)?.feature_id : ws.route.context)
  let feature = $derived(ws.plan.features.find(f => f.id === featureId))
  let title = $derived(current ? 'Run history' : ws.thread?.work_ref ? workLabel(ws.thread) : ws.thread?.title ?? 'New chat')

  function open(role: Role, thread?: string) {
    query = ''
    if (thread) ws.openThread(thread)
    else ws.newChat(role)
  }
</script>

<WorkspacePage title="Chats" search="Search chats" bind:query panes detail={!inbox}>
  {#snippet info()}
    {#if activeCount}<span class="fact"><Status state="working" size="dense" decorative/>{activeCount} active</span>{/if}
  {/snippet}
  {#snippet actions()}
    <button class="btn" aria-label="Background jobs" title="Background jobs" onclick={() => jobs = true}>
      <ListChecks size={16}/> <span class="jobs-title">Jobs</span>
      {#if ws.project!.active_jobs}<span class="mono accent">{ws.project!.active_jobs}</span>{/if}
    </button>
    <button class="btn primary" onclick={() => open(selectedRole && roleList.includes(selectedRole) ? selectedRole : 'DEV')}><Plus size={16}/> New chat</button>
  {/snippet}
  {#if ws.syncMessage}
    <div class="sync-notice row small warn" role="status">
      {ws.syncMessage}<button class="link" onclick={() => ws.refresh()}>Refresh</button>
    </div>
  {/if}
  <div class="split-view">
    {#if !compact.current || inbox}
      <aside class="sidebar" aria-label="Conversation history">
        {#if !compact.current}
        <div class="rail">
          <h2 class="eyebrow">Roles</h2>
          {#each roleList as role}
            {const Icon = $derived(icons[role])}
            {const list = $derived(ws.data!.conversations.filter(t => t.role === role))}
            <button class="role" aria-pressed={ws.role === role} onclick={() => open(role, list[0]?.id)}>
              <Icon size={16}/>{role}
              {#if !ws.stale && list.some(questionLabel)}<Status state="you" label="Question for you" size="dense" embedded/>
              {:else if list.some(t => active(t.status))}<Status state="working" label="Active" size="dense" embedded/>{/if}
            </button>
          {/each}
          {#if ws.data!.is_owner}
            <button class="role ops" aria-label="DevOps" title="DevOps · Manage server machines" onclick={() => ws.devOps()}>
              <Server size={16}/>OPS
            </button>
          {/if}
          <button class="mode" title="Project settings" onclick={() => ws.navigate({ tab: 'Settings' })}>{ws.project!.mode}</button>
        </div>
        {/if}
        <div class="history">
          {#if inbox}
            <div class="roles row" role="group" aria-label="Filter by role">
              <button aria-pressed={!filter} onclick={() => filter = ''}>All</button>
              {#each roleList as role}
                <button aria-pressed={filter === role} onclick={() => filter = role}>{role}</button>
              {/each}
              {#if ws.data!.is_owner}
                <button aria-label="DevOps" title="DevOps · Manage server machines" onclick={() => ws.devOps()}>OPS</button>
              {/if}
            </div>
          {:else}
            <div class="pane-bar">
              <h2 class="eyebrow grow">Conversations</h2>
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
              <button class="item" title={t.title} aria-current={!inbox && ws.thread?.id === t.id ? 'true' : undefined}
                onclick={() => open(t.role, t.id)}>
                <span class="row head">
                  <span class="grow">{t.work_ref ? workLabel(t) : t.title}</span>
                  {#if questionLabel(t) && !ws.stale}
                    <Status state="you" label={questionLabel(t)} embedded class={'status ' + t.status}/>
                  {:else}
                    <RunStatus status={t.status} embedded/>
                  {/if}
                </span>
                {#if t.work_ref && !t.work_ref.title.startsWith(t.title)}<span class="dim">Chat · {t.title}</span>{/if}
                {#if t.feature_ref && !t.title.endsWith(featureLabel(t.feature_ref))}<span class="dim">{featureLabel(t.feature_ref)}</span>{/if}
                <small class="row">
                  {#if inbox}<b class="mono accent">{t.role}</b>{/if}
                  {#if !t.work_ref}<span>{t.setup ? 'Manage' : t.kind}</span>{/if}
                  <time title={timestamp(t.updated_at, true)}>{timestamp(t.updated_at)}</time>
                </small>
                {#if preview && (inbox || t.question)}
                  <span class={['preview', {question: !!t.question}]}>
                    {#if t.question}<MessageCircleQuestionMark size={14}/>{/if}{preview}
                  </span>
                {/if}
              </button>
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
            <span class="mono accent">{ws.role}</span>
            <span class="sep">/</span>
            <h3 class="grow">{title}</h3>
            {#if reviewable.length}
              <div class="segments" role="group" aria-label="Conversation view">
                <button aria-pressed={!current} aria-label="Chat" onclick={() => ws.navigate({ review: undefined })}>
                  <MessagesSquare size={14}/><span>Chat</span>
                </button>
                <button aria-pressed={!!current} aria-label="Review" onclick={() => ws.navigate({ review: reviewable.at(-1)?.id })}>
                  <GitCompare size={14}/><span>Review</span>
                </button>
              </div>
            {:else}
              <span class="target truncate" title={'Dev target · ' + ws.project!.dev}>{ws.project!.dev}</span>
            {/if}
          </div>
          {#if feature && !current}
            <div class="feature row">
              <button class="link" onclick={() => ws.navigate({tab:'Roadmap',feature:feature?.id,stream:undefined})}>
                <ClipboardList size={14}/><span>{featureLabel(feature)}</span>
              </button>
              <span class="grow"></span>
              <small class="dim">Current scope</small>
              {#if !ws.thread && !inbox && !query}<button class="link" onclick={() => ws.newChat(ws.role)}>Detach</button>{/if}
            </div>
          {/if}
        </div>
        {#if unavailable}
          <div class="empty">
            <h2>{ws.role} requires Team mode</h2>
            <p>This draft can’t be sent in Solo mode.</p>
            <button class="btn" onclick={() => open('DEV')}>Open DEV chat</button>
          </div>
        {:else if current}
          <Deferred label="review" load={() => import('./Review.svelte')}>
            {#snippet children(Review)}<Review run={current} runs={reviewable}/>{/snippet}
          </Deferred>
        {:else}
          {#key ws.thread?.id ?? (ws.role + '/' + (ws.route.context ?? ''))}
            <Composer/>
          {/key}
        {/if}
      </section>
    {/if}
  </div>
</WorkspacePage>
{#if jobs}<JobPanel close={() => jobs = false}/>{/if}

<style>
  @media (max-width: 380px) { .jobs-title { display: none } }
  .feature { padding: 8px var(--gutter); border-bottom: 1px solid var(--line); background: var(--selection); max-height: 18dvh; overflow-y: auto }
  .feature .link { flex-shrink: 1; text-align: left; white-space: normal; overflow-wrap: anywhere }
  .feature small { flex: none }
  aside { display: flex }
  .rail, .history, section { display: flex; flex-direction: column; min-width: 0; min-height: 0 }
  .rail { flex: 0 0 var(--role-width); padding: 0 7px; overflow-y: auto; border-right: 1px solid var(--line) }
  .rail h2 { min-height: var(--pane-bar-height); display: flex; align-items: center; padding-left: 9px }
  .role {
    padding: 9px;
    justify-content: flex-start;
    gap: 9px;
    border-radius: 7px;
    font: 520 13px var(--mono);
    color: var(--soft);
    margin-bottom: 5px;
  }
  .role:hover { background: var(--raised) }
  .ops { margin-top: 8px; border-top: 1px solid var(--line) }
  .role[aria-pressed=true] { color: var(--accent); background: var(--selection) }
  .role :global(.st), .role :global(.sig) { margin-left: auto }
  .mode { text-transform: uppercase; letter-spacing: .14em; color: var(--dim); font-size: 10px; padding: 14px; margin-top: auto; border-top: 1px solid var(--line) }
  .mode:hover { color: var(--accent) }
  .history { flex: 1; background: var(--panel) }
  .history .pane-bar { background: inherit; padding-inline: 16px }
  .threads { min-height: 0; overflow-y: auto; padding: 8px }
  .item {
    overflow-wrap: anywhere;
    width: 100%;
    margin-bottom: 4px;
    padding: 10px;
    display: grid;
    grid-template-columns: minmax(0,1fr);
    gap: 6px;
    text-align: left;
    border: 1px solid transparent;
    border-radius: 9px;
    font-size: 13px;
    font-weight: 470;
    color: var(--soft);
  }
  .item:hover { background: var(--raised) }
  .item[aria-current] { border-color: var(--edge); background: var(--hover); color: var(--ink) }
  .item small { font-size: 11px; color: var(--dim); font-weight: 400; text-transform: capitalize }
  .item time { margin-left: auto; text-transform: none }
  .head { align-items: flex-start; gap: 10px }
  .head :global(.st), .head :global(.sig) { margin-top: 2px }
  .hint { margin: 18px 10px; font-size: 12px; line-height: 1.65; color: var(--muted) }
  section { flex: 1 }
  .chat-info { flex: none }
  .chatbar { gap: 11px }
  .chatbar h3 { font-weight: 520; overflow-wrap: anywhere; max-height: 16dvh; overflow-y: auto }
  .sep { color: #565664 }
  .mono { font-size: 13px; font-weight: 580 }
  .target { color: var(--dim); font-size: 12px; max-width: 30% }
  .roles { padding: 10px var(--gutter); border-bottom: 1px solid var(--line) }
  .roles button { font: 550 12px var(--mono); color: var(--dim); padding: 8px 0; flex: 1; border-radius: 7px }
  .roles button[aria-pressed=true] { color: var(--accent); background: var(--selection) }
  .preview { font-size: 12.5px; color: var(--dim); font-weight: 400; display: -webkit-box; line-clamp: 2; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere }
  .preview.question { color: var(--accent) }
  .question :global(svg) { margin-right: 5px; vertical-align: -2px }
  @media (max-width: 860px) {
    /* A phone keyboard can leave just a few hundred pixels. Keep the
       title and scope scrollable together, with room below to reply. */
    .chat-info { max-height: max(var(--pane-bar-height), calc(100% - 204px)); overflow-y: auto }
    .chatbar { padding: 6px var(--gutter) 6px 6px; gap: 7px }
    .threads { padding: 0 }
    .item { padding: 14px var(--gutter); margin: 0; border: 0; border-bottom: 1px solid var(--line); border-radius: 0; gap: 6px; font-size: 14px; font-weight: 560 }
    .item small { order: -1 }
    .item .mono { font-size: 11.5px }
  }
  @media (max-width: 600px) {
    .segments span, .feature small { display: none }
    .assignment { flex-wrap: wrap; row-gap: 3px }
    .assignment .sep { display: none }
    .assignment .segments { margin-left: auto }
    .assignment h3 { order: 1; flex-basis: 100%; padding-left: 8px; max-height: 23dvh }
  }
</style>
