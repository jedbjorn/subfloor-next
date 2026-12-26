<script module lang="ts">
  // Issues dismissed in this window. A list the server answered before it had the
  // dismissal must not bring one back. The same run failing again has a new time.
  const dismissed = new Set<string>()
</script>

<script lang="ts">
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import Server from '@lucide/svelte/icons/server'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import { api, message, timestamp, type AskedGroup, type CheckGroup, type CheckIn, type CheckItem, type MessageWait } from './api'
  import { roleName, stalledLine } from './roleMessages'
  import { workspace as ws } from './workspace.svelte'
  import RunStatus from './RunStatus.svelte'
  import OpenPulls from './OpenPulls.svelte'
  import { Button, Card, Checkbox, RoleCode, Status } from './lib/ui'
  import { cardLine, launchKinds } from './launchOptions'
  import QuestionTime from './QuestionTime.svelte'
  import Escalation from './Escalation.svelte'
  import LimitPause from './LimitPause.svelte'
  import { now } from './clock.svelte'
  import { workLabel } from './delivery'
  import { featureLabel, reference } from './references'
  import DecisionActions from './DecisionActions.svelte'
  import Deferred from './Deferred.svelte'
  import DecisionText from './DecisionText.svelte'
  import CardOutcome from './CardOutcome.svelte'
  import Telescope from '@lucide/svelte/icons/telescope'
  import { counts, researchTitle, researchLabel, type ResearchRun } from './research'
  import ExposureCard from './ExposureCard.svelte'
  import RefusalDetail from './RefusalDetail.svelte'
  import { refusalLine } from './refusal'
  import { mergeWords } from './merge'
  import MergeAction from './MergeAction.svelte'
  import { roleName as askerName } from './questions'
  import { opsQuestions, projectQuestions, unsentAmong } from './questions.svelte'
  import { ops } from './ops.svelte'
  import { attention } from './attention.svelte'
  import { fileDate, fileSize } from './output'

  let { visit, research, leave }: {
    visit: (item: CheckItem, review?: boolean) => void
    /** Opens a research run's report on the Research page. */
    research: (number: number) => void
    /** Closes Check in (Rotate opens the vault). */
    leave?: () => void
  } = $props()
  const groups: { key: CheckGroup; title: string; empty: string }[] = [
    { key: 'questions', title: 'Questions for you', empty: 'No questions waiting.' },
    { key: 'active', title: 'Active', empty: 'No runs in progress.' },
    { key: 'recent', title: 'Recent issues', empty: 'No blocked or failed runs.' },
  ]
  let items = $state.raw<CheckIn>()
  // A proposal can belong to a different project than the current workspace.
  let reviewing = $state<{ project: string; proposal: string }>()
  let reviewProject = $derived(ws.data?.projects.find(p => p.id === reviewing?.project && p.role === 'admin'))
  let running = $state.raw<ResearchRun[]>([])
  let error = $state('')
  let saving = $state('')
  let failure = $state('')
  // Feature files three days or less from deletion: the reminders.
  let going = $derived(attention.items.filter(i => i.area === 'evidence'))

  const issue = (item: CheckItem) => item.id + ' ' + item.updated_at
  function undismissed(list: CheckIn): CheckIn {
    const recent = list.recent.filter(item => !dismissed.has(issue(item)))
    return { ...list, recent, totals: { ...list.totals, recent: list.totals.recent - list.recent.length + recent.length } }
  }

  // Only a full workspace update changes receivedAt. Assistant text can
  // stream independently, without causing another check-in request.
  $effect(() => {
    ws.receivedAt
    if (ws.stale) {
      items = undefined
      failure = ''
      return
    }
    const controller = new AbortController()
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])
    api<{ runs: ResearchRun[] }>('/research?active=true', undefined, signal).then(result => {
      if (!controller.signal.aborted) running = result.runs
    }).catch(() => {})
    api<CheckIn>('/check-in', undefined, signal).then(result => {
      if (controller.signal.aborted) return
      items = undismissed(result)
      error = ''
    }).catch(e => {
      if (controller.signal.aborted) return
      items = undefined
      error = message(e)
    })
    return () => controller.abort()
  })

  // Its feature, where the files and Move all are.
  function openEvidence(project: string, feature: string) {
    leave?.()
    ws.navigate({ project, tab: 'Roadmap', feature, conversation: undefined, draft: undefined, context: undefined, stream: undefined })
  }

  // A thread that stopped waking opens the chat of the role that wrote, else the other.
  function openThread(wait: MessageWait) {
    const [first, second] = wait.roles
    const role = wait.from_conversation ? first : second
    const conversation = wait.from_conversation ?? wait.conversation_id
    if (!conversation) return
    visit({ role, conversation_id: conversation, project_id: wait.project_id, id: '' } as CheckItem)
  }

  function openAsked(conversation: string, project: string) {
    leave?.()
    ws.openThread(conversation, undefined, project)
  }

  // The chat that asked, or a new one with that role when it is gone: its
  // questions are there too.
  function answer(group: AskedGroup) {
    leave?.()
    if (group.role === 'OPS') {
      if (group.project_id) projectQuestions.showIn('OPS', group.project_id)
      else opsQuestions.show('OPS')
      if (group.conversation_id) ops.visit(group.conversation_id, group.project_id)
      ws.devOps(group.project_id)
      return
    }
    projectQuestions.showIn(group.role, group.project_id)
    ws.navigate({ tab: 'Chats', project: group.project_id, conversation: group.conversation_id,
      draft: group.conversation_id ? undefined : group.role, context: undefined, stream: undefined, review: undefined })
  }

  function openForm(wait: { conversation_id: string; project_id: string; run_id: string }) {
    leave?.()
    ws.navigate({ tab: 'Chats', project: wait.project_id, conversation: wait.conversation_id, turn: wait.run_id,
      draft: undefined, context: undefined, stream: undefined })
  }

  async function setThreadAside(thread: string) {
    failure = ''
    saving = thread
    try {
      await api('/messages/' + thread + '/set-aside', {}, AbortSignal.timeout(15000))
    } catch (e) {
      failure = message(e)
    } finally {
      await ws.refresh()
      saving = ''
    }
  }

  // Allow starts a follow-up in the same chat that runs the command and
  // finishes; Deny closes the question.
  async function decide(id: string, allow: boolean, always = false) {
    failure = ''
    saving = id
    try {
      await api('/runs/' + id + '/command', { allow, ...(always && { always }) }, AbortSignal.timeout(15000))
    } catch (e) {
      failure = message(e)
    } finally {
      await ws.refresh()
      saving = ''
    }
  }

  async function setAside(id: string) {
    failure = ''
    saving = id
    try {
      await api('/runs/' + id + '/set-aside', {}, AbortSignal.timeout(15000))
    } catch (e) {
      failure = message(e)
    } finally {
      await ws.refresh()
      saving = ''
    }
  }

  // A recent issue the person checked off or opened. It is gone at once.
  async function dismiss(item: CheckItem) {
    failure = ''
    dismissed.add(issue(item))
    if (items) items = undismissed(items)
    try {
      await api('/runs/' + item.id + '/set-aside', {}, AbortSignal.timeout(15000))
    } catch (e) {
      dismissed.delete(issue(item))
      failure = message(e)
    } finally {
      await ws.refresh()
    }
  }
</script>

<div class="scope small dim">Your agents on this server</div>
{#if ws.stale}
  <p class="small warn" role="status">Reconnecting…</p>
{:else if items}
  {#if failure}<p class="alert" role="alert">{failure}</p>{/if}
  {#if items.exposures?.length}
    {const open = $derived(items.exposures.filter(f => f.status === 'open').length)}
    <section aria-label="Exposed secrets">
      <h3 class="row">{#if open}<Status state="blocked" size="heading" decorative written label=""/>{/if}
        Exposed secrets <span class="mono dim">{open}</span></h3>
      {#each items.exposures as finding (finding.id)}
        <ExposureCard {finding} onrotate={leave}/>
      {/each}
    </section>
  {/if}
  {#if going.length}
    <section aria-label="Files to be deleted">
      <h3 class="row"><Status state={going.some(i => i.level === 'red') ? 'blocked' : 'waiting'} size="heading" decorative written label=""/>
        Files to be deleted <span class="mono dim">{going.length}</span></h3>
      {#each going as item (item.evidence!.feature)}
        {const due = $derived(item.evidence!)}
        <Card as="article" class="item" aria-label={'Feature ' + due.number + ' files'}>
          <div class="row">
            <div class="grow">
              <h4>Feature #{due.number} · {due.title}</h4>
              <p class="dim small">{ws.data?.projects.find(p => p.id === item.project)?.name} ·
                {due.files} {due.files === 1 ? 'file' : 'files'} · {fileSize(due.bytes)} · deleted on {fileDate(new Date(item.until! * 1000).toISOString())}</p>
            </div>
            <button class="link open" onclick={() => openEvidence(item.project!, due.feature)}>Open <ArrowRight size={14}/></button>
          </div>
        </Card>
      {/each}
    </section>
  {/if}
  {#each groups as group (group.key)}
    {const rows = $derived(items[group.key])}
    {const total = $derived(items.totals[group.key])}
    <section aria-label={group.title}>
      <h3 class="row">
        {#if group.key === 'questions'}<Status state="you" size="heading" decorative written label=""/>{/if}
        {group.title} <span class="mono dim">{total + (group.key === 'questions' ? (items.merges?.length ?? 0) + (items.refusals?.length ?? 0) + (items.messages?.length ?? 0) + (items.decisions?.length ?? 0) + (items.cards?.length ?? 0) + (items.launches?.length ?? 0) + (items.asked?.reduce((n, a) => n + a.count, 0) ?? 0) : 0)}</span>
        {#if group.key === 'recent'}<small class="dim">Last 24 hours</small>{/if}
      </h3>
      {#if rows.length < total}
        <p class="dim small">Showing the latest {rows.length} of {total}</p>
      {/if}
      {#if group.key === 'questions'}
        {#each items.asked ?? [] as wait (wait.ids[0])}
          {const unsent = $derived(unsentAmong(wait.ids))}
          {const more = $derived([wait.count > 3 && 'and ' + (wait.count - 3) + ' more', unsent && unsent + (unsent === 1 ? ' answer' : ' answers') + ' not sent'].filter(Boolean))}
          <Card as="article" class="item question asked">
            <div class="row wrap meta small dim">
              <span class="row source">
                {#if wait.role === 'OPS'}<Server size={14}/><strong>DevOps{wait.project_name ? ' · ' + wait.project_name : ''}</strong>
                {:else}<FolderGit2 size={14}/><strong>{wait.project_name}</strong>{/if}
              </span>
              <span class="row">{#if wait.role !== 'OPS'}<span class="mono">{wait.role}</span>{/if}
                <time datetime={new Date(wait.created_ms).toISOString()}>{timestamp(new Date(wait.created_ms).toISOString())}</time></span>
            </div>
            <h4 class="row"><Status state="you" label="Question for you" size="dense" decorative/> {wait.title ?? askerName(wait.role) + ' · Deleted chat'}</h4>
            {#if wait.role_message}<p class="small dim">{roleName(wait.role_message.from_role)} {wait.role_message.kind === 'escalation' ? 'escalated' : 'asked'}: {wait.role_message.subject}</p>{/if}
            <ol>{#each wait.questions as text}<li title={text}>{text}</li>{/each}</ol>
            {#if more.length}<p class="small dim">{more.join(' · ')}</p>{/if}
            <div class="row actions">
              <button class="link open" onclick={() => answer(wait)}>Answer in chat <ArrowRight size={14}/></button>
            </div>
          </Card>
        {/each}
        {#each items.merges ?? [] as pr (pr.run_id)}
          {const words = $derived(mergeWords(pr))}
          <Card as="article" class="item question">
            <div class="row wrap meta small dim">
              <span class="row source"><FolderGit2 size={14}/><strong>{pr.project_name}</strong></span>
              <span class="row"><span>Merge</span></span>
            </div>
            <h4 class="row"><Status state="you" label={words} size="dense" decorative/> PR #{pr.number} · {words}</h4>
            <div class="row actions">
              {#if pr.wait === 'yours'}<MergeAction runId={pr.run_id} compact/>{/if}
              <a class="link open" href={pr.url} target="_blank" rel="noopener noreferrer">Open on GitHub <ArrowRight size={14}/></a>
              <button class="link" onclick={() => ws.openThread(pr.conversation_id, pr.run_id, pr.project_id)}>Review</button>
            </div>
          </Card>
        {/each}
      {/if}
      {#if group.key === 'questions'}
        {#each items.refusals ?? [] as refusal (refusal.id)}
          <Card as="article" class="item question">
            <div class="row wrap meta small dim">
              <span class="row source"><FolderGit2 size={14}/><strong>{refusal.project_name}</strong></span>
              <span class="row"><span>Pull request</span>
                <time datetime={new Date(refusal.since * 1000).toISOString()}>{timestamp(new Date(refusal.since * 1000).toISOString())}</time></span>
            </div>
            <h4 class="row"><Status state="you" label="Needs you" size="dense" decorative/> {refusalLine(refusal)}</h4>
            <RefusalDetail {refusal} aside/>
            <div class="row actions">
              <button class="link" onclick={() => ws.openThread(refusal.conversation_id, refusal.run_id, refusal.project_id)}>Review <ArrowRight size={14}/></button>
            </div>
          </Card>
        {/each}
      {/if}
      {#if group.key === 'questions'}
        {#each items.cards ?? [] as wait (wait.run_id)}
          <Card as="article" class="item question decision">
            <div class="row wrap meta small dim">
              <span class="row source"><FolderGit2 size={14}/><strong>{wait.project_name}</strong></span>
              <span class="row"><span>Roadmap</span>
                <time datetime={wait.created_at} title={timestamp(wait.created_at, true)}>{timestamp(wait.created_at)}</time></span>
            </div>
            <h4 class="row"><Status state="you" label="Your call" size="dense" decorative/> {featureLabel(wait.card.feature)}</h4>
            <CardOutcome run={wait.run_id} card={wait.card}/>
            <div class="row actions">
              <button class="link" onclick={() => ws.openThread(wait.conversation_id, wait.run_id, wait.project_id)}>Review <ArrowRight size={14}/></button>
            </div>
          </Card>
        {/each}
      {/if}
      {#if group.key === 'questions'}
        {#each items.launches ?? [] as wait (wait.run_id)}
          <Card as="article" class="item question">
            <div class="row wrap meta small dim">
              <span class="row source"><FolderGit2 size={14}/><strong>{wait.project_name}</strong></span>
              <span class="row"><RoleCode code={wait.role}/>
                <time datetime={wait.created_at} title={timestamp(wait.created_at, true)}>{timestamp(wait.created_at)}</time></span>
            </div>
            <h4 class="row"><Status state="you" label="Your call" size="dense" decorative/> {launchKinds[wait.proposal.kind].label} ready to start</h4>
            <p>{cardLine(wait.proposal)}</p>
            <div class="row actions">
              <button class="link open" onclick={() => openForm(wait)}>Look at it <ArrowRight size={14}/></button>
            </div>
          </Card>
        {/each}
      {/if}
      {#if group.key === 'questions'}
        {#each items.decisions ?? [] as asked (asked.id)}
          <Card as="article" class="item question decision">
            <div class="row wrap meta small dim">
              <span class="row source"><FolderGit2 size={14}/><strong>{asked.project_name}</strong></span>
              <span class="row"><span>Decision</span>
                <time datetime={asked.created_at} title={timestamp(asked.created_at, true)}>{timestamp(asked.created_at)}</time></span>
            </div>
            <h4 class="row"><Status state="you" label="Your call" size="dense" decorative/> {reference(asked, 'Decision')}</h4>
            <DecisionText title={asked.title} decision={asked.decision}/>
            <div class="row wrap actions">
              <DecisionActions id={asked.id} name={'Decision #' + asked.number} decision={asked.decision}
                review={() => reviewing = { project: asked.project_id, proposal: asked.id }}/>
              {#if asked.conversation_id}
                <button class="link" onclick={() => openAsked(asked.conversation_id!, asked.project_id)}>Open chat <ArrowRight size={14}/></button>
              {/if}
            </div>
          </Card>
        {/each}
      {/if}
      {#if group.key === 'questions'}
        {#each items.messages ?? [] as wait (wait.thread_id)}
          <Card as="article" class="item question thread">
            <div class="row wrap meta small dim">
              <span class="row source">
                {#if wait.project_name}<FolderGit2 size={14}/><strong>{wait.project_name}</strong>
                {:else}<Server size={14}/><strong>DevOps</strong>{/if}
              </span>
              <span class="row"><MessagesSquare size={13}/><span class="mono">{wait.roles.map(roleName).join(' ↔ ')}</span>
                <time datetime={wait.created_at} title={timestamp(wait.created_at, true)}>{timestamp(wait.created_at)}</time></span>
            </div>
            <h4 class="row"><Status state="you" label="Stopped waking" size="dense" decorative/> {stalledLine(wait)}</h4>
            <div class="row actions">
              {#if wait.from_conversation || wait.conversation_id}
                <button class="link open" onclick={() => openThread(wait)}>Open chat <ArrowRight size={14}/></button>
              {/if}
              <button class="link aside" title="Hide this line here and keep the thread in chat" disabled={!!saving}
                onclick={() => setThreadAside(wait.thread_id)}>{saving === wait.thread_id ? 'Saving…' : 'Set aside'}</button>
            </div>
          </Card>
        {/each}
      {/if}
      {#each rows as item (item.id)}
        {const review = $derived(group.key === 'recent' && item.kind !== 'ask')}
        <Card as="article" class={['item', { question: !!item.question }]}>
          <div class="row wrap meta small dim">
            {const name = $derived(item.role === 'OPS' ? 'DevOps' + (item.project_name ? ' · ' + item.project_name : '') : item.project_name)}
            <span class="row source">
              {#if group.key === 'recent'}
                <Checkbox class="dismiss" title="Dismiss" aria-label={'Dismiss ' + name} onchange={() => dismiss(item)}><strong>{name}</strong></Checkbox>
              {:else}
                {#if item.role === 'OPS'}<Server size={14}/>{:else}<FolderGit2 size={14}/>{/if}
                <strong>{name}</strong>
              {/if}
            </span>
            <span class="row">
              <span class="mono">{item.role}{item.lane ? ' ' + item.lane : ''}</span>
              {#if item.role !== 'OPS' && item.kind === 'ask'}<span>{item.setup ? 'Setup' : 'Ask'}</span>{/if}
              <time datetime={item.updated_at} title={timestamp(item.updated_at, true)}>{timestamp(item.updated_at)}</time>
            </span>
          </div>
          <h4>{item.kind === 'ask' ? item.title : workLabel(item)}</h4>
          {#if item.feature_ref}<div class="small dim">{featureLabel(item.feature_ref)}</div>{/if}
          {#if item.question}
            {#if item.role_message}
              <p class="small dim">{roleName(item.role_message.from_role)} {item.role_message.kind === 'escalation' ? 'escalated' : 'asked'}: {item.role_message.subject}</p>
            {/if}
            <p>{item.question}</p>
            {#if item.escalation}<Escalation run={item.id} escalation={item.escalation}/>{/if}
            {#if item.limit}<LimitPause run={item.id} pause={item.limit} compact/>{/if}
          {:else if item.progress && item.progress.toLowerCase() !== item.status}
            <p class="small dim">{item.progress}</p>
          {/if}
          <div class="row actions">
            {#if item.live_question_id && item.expires_ms}
              {const seconds = $derived(Math.ceil((item.expires_ms - now()) / 1000))}
              <button class="link open" onclick={() => visit(item)}>{seconds > 0 ? 'Answer in chat' : 'Open chat'} <ArrowRight size={14}/></button>
              <QuestionTime {seconds}/>
            {:else if item.command}
              <button class="link open" disabled={!!saving} onclick={() => decide(item.id, true)}>Allow</button>
              <button class="link" disabled={!!saving} onclick={() => decide(item.id, false)}>Deny</button>
              {#if item.command_always}
                <button class="link" disabled={!!saving} onclick={() => decide(item.id, true, true)}>Always allow in this project</button>
              {/if}
              <button class="link" onclick={() => visit(item)}>Open chat</button>
            {:else if item.question}
              {#if !item.escalation && !item.limit}<button class="link open" onclick={() => visit(item)}>Reply in chat <ArrowRight size={14}/></button>{/if}
              {#if item.kind !== 'ask'}
                <button class="link" onclick={() => visit(item, true)}>Review</button>
              {/if}
              <button class="link aside" title="Hide this question here and keep it in chat" disabled={!!saving}
                onclick={() => setAside(item.id)}>{saving === item.id ? 'Saving…' : 'Set aside'}</button>
            {:else}
              <RunStatus status={item.status} label={item.cancel_requested ? 'Stopping…' : undefined}/>
              <button class="link open" onclick={() => { if (group.key === 'recent') void dismiss(item); visit(item, review) }}>
                {review ? 'Review' : 'Open chat'} <ArrowRight size={14}/>
              </button>
            {/if}
          </div>
        </Card>
      {:else}
        {#if group.key !== 'questions' || !(items.merges?.length || items.refusals?.length || items.messages?.length || items.decisions?.length || items.cards?.length || items.launches?.length || items.asked?.length)}<p class="dim small">{group.empty}</p>{/if}
      {/each}
    </section>
  {/each}
  {#if running.length}
    <section aria-label="Research">
      <h3 class="row"><Telescope size={16} class="accent"/> Research <span class="mono dim">{running.length}</span></h3>
      {#each running as run (run.id)}
        <Card as="article" class="item">
          <h4>{researchTitle(run)}</h4>
          <p class="small dim">{counts(run.counts.searches, run.counts.fetches)}</p>
          <div class="row actions">
            <RunStatus status={run.status} label={researchLabel(run)}/>
            <button class="link open" onclick={() => research(run.number)}>Open <ArrowRight size={14}/></button>
          </div>
        </Card>
      {/each}
    </section>
  {/if}
  <OpenPulls {leave}/>
{:else if error}
  <p class="alert" role="alert">{error}</p>
  <Button onclick={() => ws.refresh()}>Try again</Button>
{:else}
  <p class="small dim" role="status">Loading your work…</p>
{/if}

{#if reviewing && reviewProject}
  {const project = $derived(reviewProject)}
  {const proposal = $derived(reviewing.proposal)}
  <Deferred label="Review decisions" load={() => import('./DecisionReview.svelte')} close={() => reviewing = undefined}>
    {#snippet children(DecisionReview)}
      <DecisionReview {project} {proposal} close={() => reviewing = undefined}/>
    {/snippet}
  </Deferred>
{/if}

<style>
  :global(.asked) ol { list-style: none; padding: 0; margin: 4px 0; display: grid; gap: 4px }
  :global(.asked) li { font-size: 13px; font-weight: 500; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 3; line-clamp: 3; overflow: hidden; overflow-wrap: anywhere }
  .scope { margin-bottom: 18px }
  .alert { margin-bottom: 12px }
  section { display: grid; grid-template-columns: minmax(0,1fr); gap: 9px }
  section + section { margin-top: 22px }
  h3 .mono { font-weight: 500; font-size: 12px }
  h3 small { margin-left: auto; font-weight: 400 }
  section :global(.item) { padding: 12px 14px 6px; position: relative; overflow-wrap: anywhere }
  section :global(.item:hover) { border-color: var(--edge) }
  .meta { gap: 3px 7px; font-size: 11.5px }
  .meta .row { gap: 7px }
  .source { align-items: flex-start; margin-right: auto }
  .source :global(svg) { margin-top: 2px }
  /* Above the card-wide link, with room around the box for a finger. */
  section :global(.item .dismiss) { position: relative; z-index: 1; margin: -9px; padding: 9px }
  .meta strong { color: var(--soft); font-size: 12px }
  time { font-variant-numeric: tabular-nums }
  h4 { margin: 6px 0 3px; font-size: 13.5px }
  section :global(.item.question) { border-color: var(--blue-edge) }
  section :global(.item.question:hover) { border-color: var(--accent) }
  :global(.item.question) h4 { color: var(--dim); font-size: 12px; font-weight: 450 }
  :global(.item.decision) h4 { color: var(--soft); font-size: 13px; gap: 7px; align-items: flex-start }
  :global(.item.thread) h4 { color: var(--soft); font-size: 13px }
  :global(.item.question) p { font-weight: 500; margin: 5px 0 }
  .actions { justify-content: space-between; gap: 12px }
  .link { display: inline-flex; align-items: center; min-height: 34px }
  .open::after { content: ''; position: absolute; inset: 0; border-radius: 12px }
  .link:not(.open) { position: relative }
  /* Above the card-wide link, so the pointer reaches them. */
  .actions :global(.sig), .actions :global(.st), .actions :global(button.link) { position: relative; z-index: 1 }
  .aside { margin-left: auto; color: var(--dim) }
  @media (max-width: 600px) {
    .link { min-height: 40px }
    section :global(.item) { padding: 12px 12px 4px }
  }
</style>
