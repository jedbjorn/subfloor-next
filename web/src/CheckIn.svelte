<script module lang="ts">
  // Issues dismissed in this window. A list the server answered before it had the
  // dismissal must not bring one back. The same run failing again has a new time.
  const dismissed = new Set<string>()
</script>

<script lang="ts">
  import { pauseLine } from './resume'
  import ArrowRight from '@lucide/svelte/icons/arrow-right'
  import FolderGit2 from '@lucide/svelte/icons/folder-git-2'
  import Server from '@lucide/svelte/icons/server'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import { api, message, timestamp, type AskedGroup, type CheckGroup, type CheckIn, type CheckItem, type Exposure, type MessageWait, type StandstillItem } from './api'
  import { roleName, stalledLine } from './roleMessages'
  import { workspace as ws } from './workspace.svelte'
  import RunStatus from './RunStatus.svelte'
  import Cancel from './Cancel.svelte'
  import OpenPulls from './OpenPulls.svelte'
  import { Button, Card, Checkbox, RoleCode, Status } from './lib/ui'
  import { cardLine, launchKinds } from './launchOptions'
  import QuestionTime from './QuestionTime.svelte'
  import Standstill from './Standstill.svelte'
  import Escalation from './Escalation.svelte'
  import LimitPause from './LimitPause.svelte'
  import OverReserve from './OverReserve.svelte'
  import { now } from './clock.svelte'
  import { workLabel } from './delivery'
  import { featureLabel } from './references'
  import CardOutcome from './CardOutcome.svelte'
  import Telescope from '@lucide/svelte/icons/telescope'
  import { counts, researchTitle, researchLabel, type ResearchRun } from './research'
  import ExposureExceptions from './ExposureExceptions.svelte'
  import ExposureCard from './ExposureCard.svelte'
  import { handledHistory } from './exposure'
  import LeakCard from './LeakCard.svelte'
  import RefusalDetail from './RefusalDetail.svelte'
  import { refusalLine } from './refusal'
  import { mergeWords } from './merge'
  import MergeAction from './MergeAction.svelte'
  import ReleaseActions from './ReleaseActions.svelte'
  import { roleName as askerName } from './questions'
  import { opsQuestions, projectQuestions, unsentAmong } from './questions.svelte'
  import { ops } from './ops.svelte'
  import { attention } from './attention.svelte'
  import { vaultNotice } from './attention'
  import { fileDate, fileSize } from './output'

  let { visit, research, leave }: {
    visit: (item: CheckItem, review?: boolean) => void
    /** Opens a research run's report on the Research page. */
    research: (number: number) => void
    /** Closes Check in (a link in it opens a page). */
    leave?: () => void
  } = $props()
  const groups: { key: CheckGroup; title: string; empty: string }[] = [
    { key: 'questions', title: 'Questions for you', empty: 'No questions waiting.' },
    { key: 'active', title: 'Active', empty: 'No runs in progress.' },
    { key: 'recent', title: 'Recent issues', empty: 'No blocked or failed runs.' },
  ]
  let items = $state.raw<CheckIn>()
  let showHistory = $state(false)
  let openExposures = $derived((items?.exposures ?? []).filter(f => f.status === 'open'))
  let history = $state.raw<Exposure[]>()
  let historyError = $state('')
  let checkRequest: AbortController | undefined
  let running = $state.raw<ResearchRun[]>([])
  let error = $state('')
  let waiting = $derived(items?.waiting ?? 0)
  let saving = $state('')
  let failure = $state('')
  let vault = $derived(vaultNotice(attention.items))
  // Feature files three days or less from deletion: the reminders.
  let going = $derived(attention.items.filter(i => i.area === 'evidence'))

  const issue = (item: CheckItem) => item.id + ' ' + item.updated_at
  function undismissed(list: CheckIn): CheckIn {
    const recent = list.recent.filter(item => !dismissed.has(issue(item)))
    return { ...list, recent, totals: { ...list.totals, recent: list.totals.recent - list.recent.length + recent.length } }
  }

  $effect(() => {
    ws.anywhere('research')
    if (ws.stale) { running = []; return }
    const controller = new AbortController()
    api<{ runs: ResearchRun[] }>('/research?active=true', undefined, controller.signal).then(result => {
      if (!controller.signal.aborted) running = result.runs
    }).catch(() => {})
    return () => controller.abort()
  })

  $effect(() => {
    ws.anywhere('attention')
    if (!showHistory || ws.stale) { history = undefined; return }
    historyError = ''
    const controller = new AbortController()
    api<{ findings: Exposure[] }>('/exposure?history=true', undefined, controller.signal).then(result => {
      if (!controller.signal.aborted) history = handledHistory(result.findings)
    }).catch(e => { if (!controller.signal.aborted) historyError = message(e) })
    return () => controller.abort()
  })

  // Assistant text streams without causing another check-in request.
  let expired = $state(0)
  $effect(() => {
    ws.anywhere('work', 'queue', 'github', 'settings', 'releases', 'server', 'attention')
    void expired
    if (ws.stale) {
      items = undefined
      failure = ''
      return
    }
    const controller = checkRequest = new AbortController()
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])
    let timer: ReturnType<typeof setTimeout>
    api<CheckIn & { refresh_in?: number }>('/check-in', undefined, signal).then(result => {
      if (controller.signal.aborted) return
      items = undismissed(result)
      error = ''
      if (result.refresh_in != null) {
        timer = setTimeout(() => expired++, Math.max(100, result.refresh_in))
      }
    }).catch(e => {
      if (controller.signal.aborted) return
      items = undefined
      error = message(e)
    })
    return () => { controller.abort(); clearTimeout(timer) }
  })

  function choices(stop: StandstillItem) {
    return (['go', 'skip', 'stop'] as const).flatMap(choice => {
      const label = stop.buttons[choice]
      const choose = () => api<void>('/standstills/' + stop.id + '/answer', { choice }, AbortSignal.timeout(15000))
      return label ? [{ label, choose }] : []
    })
  }

  function updateExposure(finding: Exposure) {
    if (!items) return
    // A check-in read started before the action must not restore the old list.
    checkRequest?.abort()
    items = { ...items, exposures: [finding, ...(items.exposures ?? []).filter(f => f.id !== finding.id)] }
    if (history) history = handledHistory([finding, ...history.filter(f => f.id !== finding.id)])
  }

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

<div class="scope row">
  <span class="small dim grow">Your agents on this server</span>
  {#if items && !ws.stale}
    <button class="link" aria-expanded={showHistory} onclick={() => showHistory = !showHistory}>History</button>
  {/if}
</div>
{#if ws.stale}
  <p class="small warn" role="status">Reconnecting…</p>
{:else if items}
  {#if failure}<p class="alert" role="alert">{failure}</p>{/if}
  {#if showHistory}
    <section aria-label="Secret warning history">
      <h3>Secret warning history</h3>
      <ExposureExceptions/>
      {#if historyError}<p class="alert" role="alert">{historyError}</p>
      {:else if !history}<p class="small dim" role="status">Reading history…</p>
      {:else}
      {#each history as finding (finding.id)}
        <ExposureCard {finding} onchange={updateExposure}/>
      {:else}
        <p class="dim small">No handled warnings.</p>
      {/each}
      {/if}
    </section>
  {/if}
  {#if vault?.level === 'red'}
    <section aria-label={vault.text}>
      <Card pad class="row">
        <p class="grow">{vault.text}. Work that needs a key waits.</p>
        <Button size="sm" variant="primary" onclick={() => { leave?.(); ws.navigate({ global: 'vault' }) }}>Open</Button>
      </Card>
    </section>
  {/if}
  {#if openExposures.length}
    <section aria-label="Exposed secrets">
      <h3 class="row"><Status state="blocked" size="heading" decorative written label=""/>
        Exposed secrets <span class="mono dim">{openExposures.length}</span></h3>
      {#each openExposures as finding (finding.id)}
        <ExposureCard {finding} {leave} onchange={updateExposure}/>
      {/each}
    </section>
  {/if}
  {#if items.leaks?.length}
    <section aria-label="Public leaks">
      <h3 class="row"><Status state="blocked" size="heading" decorative written label=""/>
        Public leaks <span class="mono dim">{items.leaks.length}</span></h3>
      {#each items.leaks as leak (leak.id)}<LeakCard {leak} project/>{/each}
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
        {group.title} <span class="mono dim">{group.key === 'questions' ? waiting : total}</span>
        {#if group.key === 'recent'}<small class="dim">Last 24 hours</small>{/if}
      </h3>
      {#if rows.length < total}
        <p class="dim small">Showing the latest {rows.length} of {total}</p>
      {/if}
      {#if group.key === 'questions'}
        {#each items.standstills ?? [] as stop (stop.id)}
          <Card as="article" class="item question">
            <Standstill {...stop} report={text => failure = text} actions={choices(stop)}/>
          </Card>
        {/each}
        {#each items.releases ?? [] as release (release.id)}
          <Card as="article" class="item question">
            <h4>Release {release.version}</h4>
            <p>{release.line}</p>
            <ReleaseActions release={{ ...release, can: { ...release.can, clean_up: !release.can.continue && release.can.clean_up } }}/>
          </Card>
        {/each}
        {#if items.server_update}
          <Card as="article" class="item question">
            <h4>Server update</h4>
            <p>Waiting for running work to finish.</p>
            <button class="link" onclick={async () => {
              try { await api('/server-update', { action: 'cancel' }); await ws.refresh() }
              catch (error) { failure = message(error) }
            }}>Cancel update</button>
          </Card>
        {/if}
        {#each items.cli_updates ?? [] as update (update.provider)}
          <Card as="article" class="item question">
            <h4>{update.provider === 'claude' ? 'Claude Code' : 'Codex'} update</h4>
            <p>Waiting for running work to finish.</p>
            <button class="link" onclick={async () => {
              try { await api('/harness-updates', { ...update, action: 'cancel' }); await ws.refresh() }
              catch (error) { failure = message(error) }
            }}>Cancel update</button>
          </Card>
        {/each}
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
      {#each rows as item (item.waiting_check ?? item.id)}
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
          {#if !item.escalation}<h4>{item.kind === 'ask' ? item.title : workLabel(item)}</h4>{/if}
          {#if item.feature_ref}<div class="small dim">{featureLabel(item.feature_ref)}</div>{/if}
          {#if item.question}
            {#if item.role_message}
              <p class="small dim">{roleName(item.role_message.from_role)} {item.role_message.kind === 'escalation' ? 'escalated' : 'asked'}: {item.role_message.subject}</p>
            {/if}
            {#if item.escalation}
              <Escalation run={item.id} escalation={item.escalation} {item} report={text => failure = text}/>
            {:else}
              <p>{pauseLine(item.question, item)}</p>
            {/if}
            {#if item.limit}<LimitPause run={item.id} pause={item.limit} compact/>{/if}
            {#if item.reserve}<OverReserve run={item.id}/>{/if}
          {:else if item.progress && item.progress.toLowerCase() !== item.status}
            <p class="small dim">{pauseLine(item.progress, item)}</p>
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
              {#if !item.escalation && !item.limit && !item.reserve}<button class="link open" onclick={() => visit(item)}>Reply in chat <ArrowRight size={14}/></button>{/if}
              {#if item.kind !== 'ask'}
                <button class="link" onclick={() => visit(item, true)}>Review</button>
              {/if}
              <button class="link aside" title="Hide this question here and keep it in chat" disabled={!!saving}
                onclick={() => setAside(item.id)}>{saving === item.id ? 'Saving…' : 'Set aside'}</button>
            {:else}
              <RunStatus status={item.status} paused={item.paused} label={item.cancel_requested ? 'Stopping…' : undefined}/>
              <button class="link open" onclick={() => { if (group.key === 'recent') void dismiss(item); visit(item, review) }}>
                {review ? 'Review' : 'Open chat'} <ArrowRight size={14}/>
              </button>
              {#if item.machine_wait}<Cancel run={item} check={item.waiting_check}/>{/if}
            {/if}
          </div>
        </Card>
      {:else}
        {#if group.key !== 'questions' || !waiting}<p class="dim small">{group.empty}</p>{/if}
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
