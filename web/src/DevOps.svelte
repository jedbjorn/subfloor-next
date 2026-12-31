<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte'
  import ArrowLeft from '@lucide/svelte/icons/arrow-left'
  import Send from '@lucide/svelte/icons/arrow-up'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import Plus from '@lucide/svelte/icons/plus'
  import PanelRight from '@lucide/svelte/icons/panel-right'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Server from '@lucide/svelte/icons/server'
  import MessagesSquare from '@lucide/svelte/icons/messages-square'
  import { api, active, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { describeLead, providers, sameLead } from './models.svelte'
  import { MediaQuery } from 'svelte/reactivity'
  import { compact, fitChat } from './viewport.svelte'
  import { ops } from './ops.svelte'
  import { reference } from './opsReference.svelte'
  import Dialog from './Dialog.svelte'
  import Deferred from './Deferred.svelte'
  import DevOpsChats from './DevOpsChats.svelte'
  import { nextLead } from './nextLead.svelte'
  import { modelLine, whyPassed } from './nextModel'
  import DevOpsPicker from './DevOpsPicker.svelte'
  import DevOpsReference from './DevOpsReference.svelte'
  import RunStatus from './RunStatus.svelte'
  import LimitPause from './LimitPause.svelte'
  import { pauseLine, resumeLine } from './resume'
  import ExposureMark from './ExposureMark.svelte'
  import ExposureCard from './ExposureCard.svelte'
  import { exposures } from './exposure.svelte'
  import Cancel from './Cancel.svelte'
  import OperationAnswer from './OperationAnswer.svelte'
  import TurnDocs from './TurnDocs.svelte'
  import ChatStatus from './ChatStatus.svelte'
  import Stack from './Stack.svelte'
  import Thinking from './Thinking.svelte'
  import RoleMessage from './RoleMessage.svelte'
  import AnsweredCard from './AnsweredCard.svelte'
  import AskedEntry from './AskedEntry.svelte'
  import QuestionDock from './QuestionDock.svelte'
  import QuestionPanel from './QuestionPanel.svelte'
  import { split, type Question } from './questions'
  import { opsQuestions, projectQuestions } from './questions.svelte'
  import { trust } from './trust.svelte'
  import TrustCard from './TrustCard.svelte'
  import { party } from './roleMessages'
  import { runState } from './statusMap'
  import { Button, PickerButton, Status } from './lib/ui'

  // The server owner's DevOps, or that of the open project for one of its admins.
  let owner = $derived(!!ws.data?.is_owner)
  let questions = $derived(owner ? opsQuestions : projectQuestions)
  let asked = $derived(split(questions.live, 'OPS', ops.chat))
  let asks = $derived(questions.out('OPS') && [...asked.here, ...asked.earlier].some(q => q.status === 'open'))
  function word(text: string) {
    if (ops.busy || ops.draft?.retry) return
    if (compact.current) questions.fold('OPS')
    ops.edit(text)
    void tick().then(() => input?.focus())
  }
  function discuss(q: Question) {
    const prompt = ops.draft?.prompt ?? ''
    word(prompt.includes('About Q' + q.number) ? prompt : 'About Q' + q.number + (q.topic ? ' (' + q.topic + ')' : '') + ': ' + prompt)
  }
  let connections = $state(false)
  let picker = $state(false)
  let input = $state<HTMLTextAreaElement>()
  let box = $state<HTMLDivElement>()
  let nearEnd = true
  let height = $state(0)
  let paging = $state(false)
  let exhausted = $state(false)
  let accounts = $state<{ local: boolean; codex: string; claude: string }>()
  let provider = $derived<'claude' | 'codex'>(ops.model?.provider === 'claude' ? 'claude' : 'codex')
  // A default model that is signed out gives way to the next one, and OpenCode has no sign-in.
  let status = $derived(ops.backed || !ops.model || ops.model.provider === 'opencode' ? undefined : accounts?.[provider])
  let login = $derived(status === 'missing' || status === 'disconnected')
  // What the next turn runs on, as the host says.
  const answer = nextLead(() => ops.model && { primary: ops.model, fallback: ops.behind ?? null }, () => ops.chat)
  let next = $derived(ops.last?.limited?.choice === 'close' && ops.model && !ops.draft?.standard && answer.value?.passed[0]?.why === 'full'
    ? { lead: ops.model, passed: [], stopped: null, again: null } : answer.value)
  // DevOps has only role defaults behind its lead. Keep the first
  // model offered before the switch, even when the defaults change.
  let original = $derived([...ops.turns].reverse().find(t => t.limited?.first)?.limited?.first ?? ops.standard?.lead)
  const first = nextLead(() => original && ops.behind && !ops.running && !ops.last?.resume_ms &&
    !ops.draft?.standard && sameLead(original, ops.behind)
    ? { primary: original, fallback: ops.behind } : undefined, () => ops.chat)
  function switchBack() {
    if (!original) return
    if (ops.standard?.lead && sameLead(original, ops.standard.lead)) ops.choose(undefined, false, true)
    else ops.choose(original)
  }
  let line = $derived(!ops.model ? 'No model connected' : !next ? '' : next.lead ? modelLine(next.lead) : 'No model can run now')
  let why = $derived(next?.passed.map(p => whyPassed(p)) ?? [])
  // The chat list sits beside the chat, the reference beside that when there
  // is room for all three. Narrower, each opens from a control as a drawer.
  const roomy = new MediaQuery('(min-width: 1180px)')
  let listing = $state(false)
  let referring = $state(false)
  // The row pressed, until its chat has loaded.
  let target = $state<string>()
  let current = $derived(target ?? ops.chat)
  let chosen = $derived(ops.chats.find(chat => chat.id === current))
  let disabled = $derived(ops.busy || ops.loading || ops.running || ws.stale || ops.drift || !ops.draft?.prompt.trim() ||
    !ops.draft?.retry && !ops.model || (!ops.draft?.retry && login))
  let retry = $derived(ops.draft?.retry)
  let example = $derived(owner ? 'Which dev machines are available and what do I need to do next?'
    : 'Which of this project’s machines can be used now, and is one missing?')
  // Name the guide so the host supplies it to either provider.
  const walkthrough = 'Walk me through setup. $subfloor-docs first run'

  let check = 0
  async function checkAccounts() {
    const id = ++check
    const result = await api<NonNullable<typeof accounts>>('/connections', undefined, AbortSignal.timeout(15_000)).catch(() => undefined)
    if (check === id) accounts = result
  }

  onMount(() => {
    void checkAccounts()
    reference.refresh(true)
    void trust.read()
    const close = ops.open()
    return () => { close(); reference.stop() }
  })

  function pick(id: string) {
    listing = false
    if (ops.busy || (id === ops.chat && ops.page)) return
    target = id
    void ops.read(id).finally(() => { if (target === id) target = undefined })
  }

  /** Words from the reference go into the message, unsent, with the caret after them. */
  async function put(text: string, name = false) {
    referring = false
    if (!ops.add(text, name)) return
    await tick()
    input?.focus()
    input?.setSelectionRange(input.value.length, input.value.length)
  }

  fitChat()

  // A stopped question can be answered or set aside on another device.
  $effect(() => {
    ws.receivedAt
    untrack(() => { if ((ops.running || ops.last?.question) && !ops.loading) void ops.read() })
  })
  // The reference follows the workspace: it reads again when the server reports a change, not
  // for the report that was already there when the screen opened. The server starts DevOps by
  // itself too, for a box or a request: the chat list follows, at most every two seconds.
  let followed = untrack(() => ws.receivedAt)
  $effect(() => {
    const at = ws.receivedAt
    if (at === followed) return
    followed = at
    untrack(() => {
      reference.refresh()
      void trust.read()
      follow ??= setTimeout(() => { follow = undefined; void ops.read(undefined, true) }, 2000)
    })
  })
  let follow: ReturnType<typeof setTimeout> | undefined
  onDestroy(() => clearTimeout(follow))
  // An approved machine starts DevOps again in the chat that proposed it.
  let decided = untrack(() => trust.signature)
  $effect(() => {
    if (trust.signature === decided) return
    decided = trust.signature
    untrack(() => { if (!ops.busy) void ops.read() })
  })
  $effect(() => { if (!compact.current) listing = false })
  $effect(() => { if (roomy.current) referring = false })
  // A fast turn may finish while the first read is in flight.
  $effect(() => {
    if (!ops.running || ops.loading) return
    const timer = setTimeout(() => { if (!document.hidden) void ops.read() }, 5000)
    return () => clearTimeout(timer)
  })
  $effect(() => {
    current
    nearEnd = true
    exhausted = false
  })
  $effect(() => {
    ops.last
    height
    if (nearEnd) void tick().then(() => { if (box) box.scrollTop = box.scrollHeight })
  })
  $effect(() => {
    ops.draft?.prompt
    if (input) {
      input.style.height = 'auto'
      input.style.height = input.scrollHeight + 'px'
    }
  })

  async function older() {
    paging = true
    const first = box?.querySelector<HTMLElement>('article')
    const offset = first?.offsetTop ?? 0
    try {
      const count = await ops.earlier()
      exhausted = count !== undefined && count < 50
      await tick()
      if (first?.isConnected && box) box.scrollTop += first.offsetTop - offset
    } catch (e) { ops.error = message(e) }
    finally { paging = false }
  }
</script>

<!-- Full width: the chat sits beside its history and side panels. -->
<main aria-label="DevOps">
  <div class="pane-bar">
    <button class="icon" onclick={() => ws.navigate({ ops: undefined })} aria-label="Back from DevOps"
      title={ws.project ? 'Back to ' + ws.project.name : 'Back to Welcome'}><ArrowLeft size={18}/></button>
    <h1 class="grow row"><Server class="accent" size={18}/>DevOps{#if !owner}<span class="truncate dim scope">{ws.project?.name}</span>{/if}</h1>
    {#if owner && !roomy.current && !compact.current}
      <button class="link" aria-haspopup="dialog" onclick={() => referring = true}><PanelRight size={15}/> Reference</button>
    {/if}
    <button class="link" onclick={() => connections = true}>Connections</button>
    <button class="icon" aria-label="Refresh DevOps" title="Refresh DevOps" disabled={ops.loading || ops.busy}
      onclick={() => { void ops.read(); void checkAccounts(); reference.refresh(true) }}><RefreshCw size={15} class={ops.loading ? 'spin' : ''}/></button>
  </div>
  {#if ws.syncMessage}<div class="sync-notice small warn" role="status">{ws.syncMessage}</div>{/if}
  {#if ops.error}<div class="alert" role="alert">{ops.error}</div>{/if}
  <!-- Three columns: the chats, the chat, the reference. The chat's own markup keeps its indent below. -->
  <div class="frame">
  {#if !compact.current}
    <aside class="chats" aria-label="DevOps chat history" data-panel>
      <DevOpsChats {current} {pick}/>
    </aside>
  {/if}
  <section class="chat" aria-label="DevOps chat">
  {#if ops.page && ops.draft}
    {#if compact.current}
      <div class="history row inner">
        <PickerButton class="grow" label="DevOps chats" data-chat={current} selected={chosen?.title ?? 'New chat'}
          meta={chosen && timestamp(chosen.updated_at)} onclick={() => listing = true}/>
        <Button size="field" round aria-label="New chat" title="New chat" disabled={ops.busy || !current} onclick={() => pick('')}><Plus size={16}/></Button>
        {#if owner}<Button size="field" round aria-label="Reference" title="Reference" aria-haspopup="dialog" onclick={() => referring = true}><PanelRight size={16}/></Button>{/if}
      </div>
    {/if}
    <div class="scroll" bind:this={box} bind:clientHeight={height} role="log" aria-label="DevOps conversation"
      onscroll={e => { nearEnd = e.currentTarget.scrollHeight - e.currentTarget.scrollTop - e.currentTarget.clientHeight < 80 }}>
      {#if ops.turns.length}
        <div class="inner">
          {#each exposures.items.filter(f => owner && !f.project_id && f.status === 'open') as finding (finding.id)}
            <div class="exposed"><ExposureCard {finding}/></div>
          {/each}
          {#if ops.turns.length >= 50 && !exhausted}
            <Button disabled={paging} onclick={older}>Load older turns</Button>
          {/if}
          {#each ops.turns as turn (turn.id)}
            {const woke = $derived(turn.role_messages?.find(m => m.place === 'woke'))}
            <article>
              <div class="meta row user"><time title={timestamp(turn.created_at, true)}>{timestamp(turn.created_at)}</time>{woke ? 'From ' + party(woke.from_role, woke.from_seat, woke.from_project, true) : turn.started_by === 'box' || turn.started_by === 'request' ? 'From the server' : 'You'}</div>
              {#if woke}<div class="woke"><RoleMessage message={woke} ops/></div>
              {:else if turn.answers?.some(a => a.place === 'woke')}{#each turn.answers.filter(a => a.place === 'woke') as card (card.id)}<AnsweredCard {card} role="OPS"/>{/each}
              {:else if turn.started_by === 'box' || turn.started_by === 'request'}
                <details class="woke small"><summary>{turn.prompt.split('\n')[0]}</summary><div class="task dim">{turn.prompt.split('\n').slice(1).join('\n')}</div></details>
              {:else}<div class="prompt">{turn.prompt}</div>{/if}
              {#each turn.role_messages?.filter(m => m.place === 'read') ?? [] as note (note.id)}
                <div class="woke"><RoleMessage message={note} ops/></div>
              {/each}
              {#each turn.answers?.filter(a => a.place !== 'woke') ?? [] as card (card.id)}<AnsweredCard {card} role="OPS"/>{/each}
              <div class="meta row wrap">
                <strong class="accent">DevOps</strong>{#if !active(turn.status)}<RunStatus status={turn.status} paused={!!turn.resume_ms || turn.limited?.choice === 'close'}/>{/if}
                <ExposureMark run={turn.id}/>
                <span title={turn.route_reason || undefined}>{describeLead(turn)}</span>
                {#if turn.skills?.includes('subfloor-docs')}<TurnDocs section={turn.context_stats?.docs?.section}/>{/if}
              </div>
              <!-- A turn at work is the thinking line: the mark, what it is doing, the stop. No card until there is an answer. -->
              <div class={['reply', { working: active(turn.status) && !turn.answer }]}>
                {#if resumeLine(turn)}<p class="small dim">{resumeLine(turn)}</p>{/if}
                {#if turn.answer}<OperationAnswer text={turn.answer} receipt={turn.context_stats?.receipt}/>{/if}
                {#each turn.role_messages?.filter(m => m.place === 'sent') ?? [] as sent (sent.id)}
                  <RoleMessage message={sent} ops/>
                {/each}
                {#if turn.asked}<AskedEntry asked={turn.asked} role="OPS" show={() => questions.show('OPS')}/>{/if}
                {#if active(turn.status)}
                  {const stopping = $derived(turn.cancel_requested || turn.progress === 'Stopping…')}
                  <div class="row current">
                    {#if turn.status === 'running' && !stopping && !ws.stale}
                      <Thinking/>
                    {:else}
                      <Status state={runState(turn.status, { stale: ws.stale, stopping })} size="heading" decorative live={false} class="held"/>
                    {/if}
                    <span class="dim grow">{turn.progress || 'Waiting for an agent'}</span><Cancel run={turn}/>
                  </div>
                {:else if turn.resume_ms && turn.limited?.offer}
                  <LimitPause run={turn.id} turn offer={{ from: turn.provider, lead: turn.limited.offer }} pause={{ seat: 'OPS' }}/>
                {:else if !turn.answer || turn.status === 'failed' || turn.status === 'blocked'}
                  <p class={turn.status === 'failed' ? 'bad' : 'dim'}>{pauseLine(turn.progress, turn)}</p>
                  {#if turn.resume_ms}<LimitPause run={turn.id} turn pause={{ seat: 'OPS', reset_at: turn.limited?.reset_at }}/>{/if}
                {/if}
              </div>
            </article>
          {/each}
        </div>
      {:else}
        <div class="empty">
          <div class="art"><Stack/></div>
          <h2>{owner ? 'What does this server need?' : 'What do this project’s machines need?'}</h2>
          <p>{owner ? 'Ask DevOps to set up this server, bring in v1 projects or add dev machines.'
            : 'Ask DevOps to check a machine, reset a test box or get another one.'}</p>
          {#if owner && !ws.project}
            <p><button class="link" onclick={() => ws.navigate({ ops: undefined })}>Add your first project</button></p>
          {/if}
          <div class="row wrap examples">
            {#if owner}
              <Button variant="primary" disabled={ops.busy || !!ops.draft.prompt.trim()} onclick={() => { ops.edit(walkthrough); input?.focus() }}>
                <MessagesSquare size={15}/> Walk me through setup
              </Button>
            {/if}
            <Button disabled={ops.busy || !!ops.draft.prompt.trim()} onclick={() => { ops.edit(example); input?.focus() }}>
              <Server class="accent" size={15}/> Check available machines
            </Button>
          </div>
        </div>
      {/if}
    </div>

    <QuestionDock {questions} role="OPS" conversation={ops.chat} inner/>
    {#if owner && trust.pending.length}
      <div class="inner approvals">
        {#each trust.pending as device (device.id)}<TrustCard {device}/>{/each}
      </div>
    {/if}
    <div class="composer inner">
      {#if current}<ChatStatus cid={current} version={ops.page}/>{/if}
      {#if retry}
        <div class="note warn row wrap" role="alert">
          Delivery unconfirmed. Discarding won’t cancel queued work.
          <button class="link" disabled={disabled} onclick={() => ops.send()}>Retry original request</button>
          <button class="link" disabled={ops.busy} onclick={() => ops.draft.retry = undefined}>Discard retry</button>
        </div>
      {:else if ops.drift}
        <div class="note warn row wrap" role="status">
          The model choice changed elsewhere.
          <button class="link" onclick={() => { ops.choose(); ops.error = '' }}>Use {describeLead(ops.current!)}</button>
        </div>
      {:else if !ops.model && ws.data?.role_defaults?.connect}
        <div class="note" role="status">{ws.data.role_defaults.connect}</div>
      {:else if login || status === 'unavailable'}
        <div class="note row wrap" role="status">
          <span class="grow">{status === 'missing' ? 'Install ' + providers[provider] + ' on the server.'
            : status === 'unavailable' ? 'Couldn’t confirm the ' + providers[provider] + ' connection.'
            : accounts?.local && provider === 'codex' ? 'Sign in to Codex through Connections.'
            : 'Sign in to ' + providers[provider] + ' on the server.'} Keep credentials out of chat.</span>
          <Button onclick={() => connections = true}>Check connections</Button>
        </div>
      {:else if next?.stopped || !ops.behind && why[0]}
        <div class="note" role="status">{next?.stopped || why[0]}</div>
      {:else if ops.last?.question}
        <div class="note">Sending starts a new paid DevOps turn.</div>
      {/if}
      <div class="box">
        <textarea bind:this={input} value={ops.draft.prompt} rows="2" aria-label="Message DevOps"
          disabled={ops.busy || !!retry} placeholder={ops.running ? 'Draft a message for later…'
            : ops.last?.question ? 'Reply to DevOps…' : 'Tell DevOps what you need…'}
          oninput={event => ops.edit(event.currentTarget.value)}
          onkeydown={e => {
            if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
              e.preventDefault()
              if (!e.repeat && !disabled && !retry) void ops.send()
            }
          }}></textarea>
        <div class="row">
          <span class="small dim grow">{owner ? 'Server owner · Can change dev machines' : 'Project admin · This project’s machines only'}</span>
          <Button variant="primary" round aria-label="Send message" title="Send message (Enter)"
            disabled={disabled || !!retry} onclick={() => ops.send()}><Send size={20}/></Button>
        </div>
      </div>
      <button class="model" aria-label="Choose DevOps model" disabled={ops.busy || ops.loading || !!retry}
        aria-busy={!line} title={[next?.lead && describeLead(next.lead), ...why].filter(Boolean).join(' · ') || undefined} onclick={() => picker = true}>
        <span class={['truncate', { waiting: !line }]}>{(line || modelLine(ops.model!)) + (ops.model && next ? ' | ' + (ops.configured ? 'Configured' : 'Default') : '')}</span><ChevronDown size={14}/>
        {#if ops.draft.saving !== undefined}<strong class="accent">Save on send</strong>{/if}
      </button>
      {#if first.value?.lead && !first.value.passed.length && original}
        <button class="link small" disabled={ops.busy || ops.loading || !!retry}
          onclick={switchBack}>Switch back to {modelLine(original)}</button>
      {/if}
    </div>
    {#if picker}
      <DevOpsPicker current={ops.model} {next} saved={ops.page.choice} keep={owner} own={!ops.page.standard} standard={ops.standard} saving={ops.draft.saving !== undefined}
        close={() => picker = false} apply={(choice, save) => { ops.choose(choice, save, !choice); picker = false; ops.error = '' }}/>
    {/if}
  {:else if ops.loading}
    <p class="empty" role="status">Loading DevOps…</p>
  {/if}
  </section>
  {#if ops.page}
    {#key ops.chat}
      <QuestionPanel {questions} role="OPS" conversation={ops.chat || undefined} working={ops.running}
        {discuss} move={text => word([ops.draft?.prompt.trim(), text].filter(Boolean).join('\n'))} openChat={q => pick(q.conversation_id!)}/>
    {/key}
  {/if}
  {#if owner && roomy.current && !asks}
    <aside class="rail" aria-label="Reference" data-panel>
      <DevOpsReference {put}/>
    </aside>
  {/if}
  </div>
</main>
{#if listing && compact.current}
  <Dialog title="DevOps chats" drawer="left" close={() => listing = false}>
    <DevOpsChats {current} {pick} drawer/>
  </Dialog>
{/if}
{#if owner && referring && !roomy.current}
  <Dialog title="Reference" drawer close={() => referring = false}>
    <DevOpsReference {put} leave={() => referring = false} drawer/>
  </Dialog>
{/if}
{#if connections}
  <Dialog title="Connections" close={() => { connections = false; void checkAccounts() }}>
    <Deferred label="connections" inline load={() => import('./Connections.svelte')}>
      {#snippet children(Connections)}<Connections/>{/snippet}
    </Deferred>
  </Dialog>
{/if}

<style>
  main, .scroll, article, .chat, aside { display: flex; flex-direction: column; min-height: 0; min-width: 0 }
  main, .scroll, .chat { flex: 1 }
  .frame { position: relative; flex: 1; display: flex; min-height: 0; min-width: 0 }
  aside { overflow-y: auto; overscroll-behavior: contain }
  /* The chats: the page's own surface, parted by a hairline. */
  .chats { flex: 0 0 clamp(236px, 19vw, 300px); padding: 0 12px 14px; background: var(--bg); border-right: 1px solid var(--line) }
  /* The reference: one step darker, as a rail. */
  .rail { flex: 0 0 clamp(300px, 24vw, 364px); padding: 0 16px 22px; background: var(--rail); border-left: 1px solid var(--line) }
  h1 { font-size: 19px }
  .pane-bar { gap: 18px }
  .scroll { overflow-y: auto; overflow-anchor: none; padding-block: 14px }
  .inner { margin-inline: auto; width: min(100%, 945px); padding-inline: var(--gutter) }
  .history { margin-top: 12px; margin-bottom: 5px }
  .art { width: 178px; margin: auto }
  .empty h2 { font-size: clamp(22px, 2vw, 26px) }
  .empty p { margin-top: 8px; line-height: 1.65; font-size: 13.5px }
  .examples { justify-content: center }
  .meta { margin: 18px 0 7px; color: var(--dim); font-size: 11.5px; overflow-wrap: anywhere }
  .meta strong { font: 600 12.5px var(--mono) }
  .user { align-self: flex-end; margin-top: 8px }
  .prompt, .reply { max-width: 94%; border-radius: 4px 14px 14px; padding: 14px 17px; overflow-wrap: anywhere }
  .scope { font-weight: 400; font-size: 14px }
  .approvals { display: grid; grid-template-columns: minmax(0,1fr); gap: 10px; padding-block: 8px }
  .task { white-space: pre-wrap; overflow-wrap: anywhere; margin-top: 8px }
  .woke { align-self: flex-start; width: min(94%, 40rem) }
  .prompt {
    align-self: flex-end; white-space: pre-wrap; background: var(--blue-wash); padding: 11px 15px;
    border: 1px solid color-mix(in srgb, var(--blue) 28%, transparent); border-radius: 14px 14px 4px 14px;
  }
  .reply {
    align-self: flex-start; background: var(--panel); border: 1px solid var(--line); box-shadow: var(--lit), var(--lift-1);
    display: grid; grid-template-columns: minmax(0,1fr); gap: 10px;
  }
  .current { flex-wrap: wrap; min-width: min(45vw, 360px); min-height: 28px; gap: 6px 12px; font-size: 13px }
  .current :global(.bad) { flex-basis: 100% }
  /* The line starts under the name above it, and the words do not move when the mark changes. */
  .current :global(.sf-working.thinking) { margin-inline: 0 }
  .current :global(.held) { width: 20px; justify-content: center }
  .reply.working { background: none; border-color: transparent; box-shadow: none; padding: 4px 0; max-width: 100% }
  .composer { padding-block: 8px max(8px,env(safe-area-inset-bottom)) }
  .box { border: 1px solid var(--line); background: var(--panel); border-radius: 14px; padding: 14px 14px 12px 16px; box-shadow: var(--lit), var(--lift-2) }
  .box:focus-within { border-color: var(--blue-edge) }
  textarea { min-height: 52px; max-height: min(250px, 24dvh); padding: 2px 4px; background: transparent; border: 0; resize: none; font-size: 14px; box-shadow: none }
  .model { font-size: 12px; min-height: 32px; color: var(--dim); max-width: 100%; padding-inline: 5px }
  .model:hover { color: var(--ink) }
  .model strong { white-space: nowrap }
  .waiting { visibility: hidden }
  .note { font-size: 13px; margin-bottom: 10px; padding: 8px; background: var(--selection); border-radius: 8px }
  .note .link { white-space: normal; max-width: 100%; overflow-wrap: anywhere }
  @media (max-width: 600px) {
    h1 { font-size: 15px }
    h1 :global(svg) { display: none }
    .pane-bar { padding-inline: 5px; gap: 10px }
    .prompt, .reply { max-width: 100%; padding: 10px 12px }
    .box { padding: 9px }
    .note .grow { flex-basis: 100% }
    textarea { font-size: 16px }
    .empty { padding: 12px var(--gutter) }
  }
  @media (max-width: 380px) {
    .pane-bar { gap: 6px }
    .pane-bar :global(.link) { font-size: 11px }
    .pane-bar :global(.link svg) { display: none }
    h1 { font-size: 14px }
  }
  @media (max-height: 720px) { .art { display: none } }
  .exposed :global(.item) { padding: 12px 14px 6px; overflow-wrap: anywhere }
</style>
