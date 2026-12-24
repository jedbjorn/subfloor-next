<script lang="ts">
  import { untrack, tick } from 'svelte'
  import Send from '@lucide/svelte/icons/arrow-up'
  import Pickaxe from '@lucide/svelte/icons/pickaxe'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import Play from '@lucide/svelte/icons/play'
  import Shield from '@lucide/svelte/icons/shield'
  import Radio from '@lucide/svelte/icons/radio'
  import { active, api, ApiError, message, type Run } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { draftKey, hasDraft, setupDraft } from './drafts'
  import { activeUnit, canSteer, liveRound, outcome, turnCount, unitLabel } from './delivery'
  import BuildReview from './BuildReview.svelte'
  import Deferred from './Deferred.svelte'
  import DevSetup from './DevSetup.svelte'
  import { devSetup } from './devSetup.svelte'
  import { chatAssignment } from './chatAssignment'
  import Stack from './Stack.svelte'
  import Transcript from './Transcript.svelte'
  import LaunchForm from './LaunchForm.svelte'
  import { launchKinds } from './launchOptions'
  import SprintPreview from './SprintPreview.svelte'
  import { sprintCommand } from './sprintGo'
  import { mergeCommand } from './merge'
  import { allowCommand } from './roleMessages'
  import { sprintPreview } from './sprintPreview'
  import { featureScope, type Feature } from './planning'
  import RetrySubmission from './RetrySubmission.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import StarterCards from './StarterCards.svelte'
  import { starterCard, type StarterKey } from './starters'
  import { compact, fitChat } from './viewport.svelte'
  import { initialSelection, models, providers, type Selection } from './models.svelte'
  import JobWake from './JobWake.svelte'
  import ChatStatus from './ChatStatus.svelte'
  import { Button, Segmented } from './lib/ui'
  import QuestionDock from './QuestionDock.svelte'
  import { projectQuestions } from './questions.svelte'
  import type { Question } from './questions'

  let sprint = $state<{ feature?: Feature; drive?: boolean; pin?: Partial<Record<'DEV'|'REV'|'PLN', Selection>> }>()
  let reviewOptions = $state(!!devSetup.paused?.review)
  let helperOptions = $state(false)
  const key = draftKey(ws.role, ws.thread?.id, ws.route.context)
  ws.drafts[key] ??= {
    kind: ws.thread?.kind === 'build' ? 'build' : 'ask', prompt: '', wake: false,
    selection: initialSelection(ws.role, ws.runs.at(-1)), last: ws.runs.at(-1)?.id,
  }
  const draft = untrack(() => ws.drafts[key])
  $effect(() => {
    const last = ws.runs.at(-1)
    if (last?.id !== draft.last) {
      helperOptions = false
      if (!draft.choseLead && !draft.prompt.trim() && !draft.busy && !draft.snapshot) {
        draft.selection = initialSelection(ws.role, last)
        if (last?.kind === 'ask') draft.kind = 'ask'
      }
      draft.last = last?.id
    }
  })
  let busy = $derived(!!draft.busy)
  let pending = $derived(ws.pending[key])
  let original = $derived(pending?.sprint_go ? draft.retryText : pending?.prompt)
  let input: HTMLTextAreaElement
  let latest = $derived(ws.runs.at(-1))
  let running = $derived(active(latest?.status))
  let stage = $derived(latest?.delivery?.stage)
  let live = $derived(latest && !ws.question && canSteer(latest) ? latest : undefined)
  let repairing = $derived(running && stage === 'repair')
  let round = $derived(latest?.delivery ? liveRound(latest.delivery) : undefined)
  let unit = $derived(activeUnit(latest?.delivery))
  let provider = $derived(unit?.developer?.provider ?? (repairing ? live?.delivery?.repairer?.provider : undefined) ?? live?.provider)
  // Consecutive units share a stage, candidate round and sometimes a native session.
  let target = $derived((running ? 'live/' : 'next/') + (latest?.id ?? '') +
    (running && stage ? '/' + stage + '/' + round + '/' + (unit?.id ?? '') : ''))
  let retarget = $derived(!!draft.prompt.trim() && draft.target !== undefined && draft.target !== target)
  let preview = $derived(draft.sprint && !running && !pending && !retarget ? sprintPreview(draft.sprint.command, draft.selection) : undefined)
  let changed = $derived(!!preview && draft.sprint?.snapshot !== preview.snapshot)
  let build = $derived(!running && !preview && draft.kind === 'build')
  let paused = $derived(build && !pending && ws.project!.dev_paused)
  let assignment = $derived(chatAssignment(draft))
  let review = $derived(build ? assignment.review : undefined)
  let changedDraft = $derived(!running && !preview && !pending && !retarget && !!draft.snapshot && draft.snapshot !== assignment.snapshot)
  let card = $derived(ws.thread || running || preview || pending ? undefined : starterCard(ws.role, ws.project!.role === 'admin', draft.starter))
  let blocked = $derived(build && !pending && assignment.blocked)
  let lead = $derived(models.resolve(ws.role, draft.selection))
  let canBuild = $derived(ws.role === 'DEV')
  let canManage = $derived(ws.role === 'ADM' && ws.project!.role === 'admin')
  let unset = $derived(canBuild && ws.project!.role === 'admin' && !ws.project!.verify)
  let canChoose = $derived(!running && !preview && !pending)
  let mixed = $derived(canChoose ? assignment.mixed : undefined)
  let helpersChanged = $derived(mixed && assignment.helpersChanged)
  let wakeBlocked = $derived(build && !pending && draft.wake && !assignment.fields.wake_on_jobs)
  let disabled = $derived(busy || ws.stale || paused || retarget || !(draft.prompt.trim() || card?.opening) || !!blocked || changedDraft || wakeBlocked ||
    !!helpersChanged || (pending ? running || draft.prompt.trim() !== original :
      preview ? !preview.request || changed : !running && !!lead.issue))
  let team = $derived(ws.project!.mode !== 'solo')
  const prompts = {
    DEV: 'How does this project work? Show me the main entry points and how to run it.',
    ADM: 'How should this project be built and verified? Suggest a local verification command.',
    REV: 'Review the latest commit for correctness and point out any missing tests.',
  }
  const descriptions = {
    DEV: 'Fix a bug, make a small change, or ask.',
    ADM: 'Ask how to verify the project.',
    REV: 'Check code for risks.',
    PLN: 'Anything new starts here: agree on it, then start it.',
  }

  function capture() {
    draft.snapshot = assignment.snapshot
    draft.error = ''
  }

  // Capture prefilled questions as well as operator-authored messages.
  if (draft.prompt.trim() && !draft.snapshot) draft.snapshot = untrack(() => assignment.snapshot)

  function change(update: () => void) {
    const stale = changedDraft
    update()
    if (!stale) capture()
  }

  // The last turn waits on a usage limit: another model carries it on.
  async function carryOn({ provider, model, effort }: Selection) {
    draft.busy = true
    draft.error = ''
    try {
      await api('/runs/' + latest!.id + '/limit', { choice: 'continue', pick: { provider, model, effort } }, AbortSignal.timeout(15000))
      await ws.refresh()
      draft.selection = initialSelection(ws.role, latest)
    } catch (e) {
      draft.error = message(e)
    } finally { finish() }
  }

  function select(selection: Selection) {
    if (latest?.resume_ms && !latest.delivery && selection.model && !draft.prompt.trim() && !busy) return void carryOn(selection)
    change(() => {
      draft.selection = selection
      draft.choseLead = true
    })
  }

  function defaults() {
    change(() => {
      draft.review = draft.helpers = undefined
      draft.wake = false
    })
  }

  function resize() {
    if (!input) return
    input.style.height = 'auto'
    input.style.height = input.scrollHeight + 'px'
  }

  $effect(() => {
    draft.prompt
    if (!ws.question) void tick().then(resize)
  })

  fitChat()

  // Keep the intended turn attached to the draft, even if it ends on
  // another device before Enter. Never silently start a new assignment.
  function edit(value: string, authored = false) {
    if (!value.trim()) {
      if (draft.prompt.trim()) draft.helpers = undefined
      draft.target = draft.snapshot = undefined
    } else {
      if (draft.target === undefined) draft.target = target
      if (!draft.snapshot && !running) capture()
    }
    if (draft.prompt.trim() !== value.trim()) draft.updateId = undefined
    // Restored prompts, handoffs and late steering stay literal through edits
    // until cleared. A live refresh can invalidate a command, never create one.
    draft.literal = !!value.trim() && (draft.literal || !authored || running || !!draft.target?.startsWith('live/'))
    const command = !draft.literal && sprintCommand(value)
    if (!command) draft.sprint = undefined
    else if (!draft.sprint || draft.prompt.trim() !== value.trim()) {
      draft.sprint = { command, snapshot: sprintPreview(command, draft.selection).snapshot }
    }
    draft.prompt = value
    draft.error = ''
  }

  function restore(body: string) {
    if (ws.role === 'ADM') ask()
    edit(body)
    input.focus()
  }

  // From the question panel. The words name the question for the agent and stay
  // the person's to edit.
  function put(text: string) {
    if (busy || pending) return
    if (compact.current) projectQuestions.fold(ws.role)
    edit(text)
    void tick().then(() => {
      input.focus()
      input.setSelectionRange(text.length, text.length)
    })
  }
  export function discuss(q: Question) {
    const about = 'About Q' + q.number + (q.topic ? ' (' + q.topic + ')' : '') + ': '
    if (!draft.prompt.includes('About Q' + q.number)) put(about + draft.prompt)
    else put(draft.prompt)
  }
  export function move(text: string) {
    put((draft.prompt.trim() ? draft.prompt.trimEnd() + '\n' : '') + text)
  }

  function moveDraft() {
    if (ws.role === 'ADM') ask()
    delete ws.pending[key]
    if (running) {
      draft.literal = true
      draft.sprint = undefined
    }
    if (draft.selection.previous && draft.selection.previous.id !== latest?.id) {
      draft.selection = initialSelection(ws.role, latest)
    }
    draft.target = target
    capture()
    draft.updateId = undefined
    draft.error = ''
    input.focus()
  }

  function finish() {
    draft.busy = false
    void tick().then(() => {
      if (document.activeElement === document.body && !compact.current) input?.focus()
    })
  }

  // If the POST response was lost but the receipt arrived over the live
  // connection, the transcript is authoritative, even while the POST hangs.
  $effect(() => {
    const id = draft.updateId
    if (id && ws.runs.some(run => run.inputs.some(item => item.id === id))) {
      edit('')
      if (busy) finish()
    }
  })

  // A delayed receipt belongs to the submitted text, never to newer edits.
  $effect(() => {
    const request = pending
    if (!busy && request && ws.receipt(request)) {
      const unchanged = draft.prompt.trim() === original
      delete ws.pending[key]
      if (unchanged) {
        draft.helpers = undefined
        draft.wake = false
        draft.review = undefined
        edit('')
      }
    }
  })

  async function steer(run: Run, prompt: string) {
    // Keep this ID across network retries. A late response must never
    // overwrite a new draft typed after seeing the original receipt.
    const id = draft.updateId ??= crypto.randomUUID()
    try {
      await api('/runs/' + run.id + '/steer', { id, body: prompt, stage: run.delivery?.stage,
        round: run.delivery ? liveRound(run.delivery) : undefined, unit: activeUnit(run.delivery)?.id }, AbortSignal.timeout(15_000))
      if (draft.updateId !== id) return
      edit('')
    } catch (e) {
      if (draft.updateId !== id) return
      draft.error = e instanceof ApiError && e.status < 500 ? message(e) :
        'Couldn’t confirm delivery. Retry the same update to avoid sending it twice.'
    }
    finish()
    void ws.refresh()
  }

  let granted = $state('')
  // The operator's own permission for ADM to write to DEV once: the button
  // after ADM was refused, or `allow adm dev` typed here. Never a model's.
  let refusedDev = $derived(ws.role === 'ADM' && !!latest?.answer?.includes('to DEV only after you allow it'))
  async function allowDev(text?: string) {
    draft.busy = true
    draft.error = ''
    try {
      const result = await api<{ line: string }>('/projects/' + ws.project!.id + '/messages/allow', text ? { text } : {})
      granted = result.line
      if (text) edit('')
    } catch (e) {
      draft.error = message(e)
    } finally { finish() }
  }
  async function send() {
    if (disabled || ws.question || (running && !live)) return
    if (draft.sprint && !pending && !preview?.request) return
    if (!draft.prompt.trim() && card?.opening) edit(card.opening)
    const prompt = draft.prompt.trim()
    if (new TextEncoder().encode(prompt).length > (live ? 16384 : 32768)) {
      draft.error = live ? 'Shorten this update to 16 KiB or less.' : 'Shorten this message to 32 KiB or less.'
      return
    }
    draft.busy = true
    draft.error = ''
    granted = ''
    if (live) return steer(live, prompt)
    // `merge #N` typed here is the operator's own grant, parsed exactly by the
    // server too. It never reaches a model.
    const number = !draft.literal ? mergeCommand(prompt) : undefined
    if (!draft.literal && ws.role === 'ADM' && allowCommand(prompt)) return allowDev(prompt)
    if (number) {
      try {
        await api('/projects/' + ws.project!.id + '/merge-command', { text: prompt, request_id: crypto.randomUUID() })
        granted = 'PR #' + number + ' merges when it’s ready.'
        edit('')
      } catch (e) {
        draft.error = message(e)
      } finally { finish() }
      return
    }
    try {
      const creating = !ws.thread
      if (preview) draft.retryText = prompt
      const submitted = draft.selection
      const prior = latest?.id
      await ws.send(key, pending ?? preview?.request ?? { ...assignment.fields, prompt })
      if (submitted === draft.selection && !preview) {
        draft.choseLead = false
        if (!creating && latest?.id !== prior) draft.selection = initialSelection(ws.role, latest)
      }
      draft.wake = false
      draft.helpers = undefined
      draft.review = undefined
      if (creating) delete ws.drafts[key]
      edit('')
    } catch (e) {
      // Only the frozen retry may use an unconfirmed permission.
      if (ws.pending[key]) draft.helpers = undefined
      draft.error = message(e)
    } finally { finish() }
  }

  function ask() {
    draft.kind = 'ask'
    draft.review = draft.helpers = undefined
    draft.wake = false
    capture()
  }

  function authorizeBuild() {
    if (!canBuild || busy || pending || draft.kind === 'build') return
    change(() => {
      draft.kind = 'build'
      draft.starter = undefined
    })
    input.focus()
  }

  // The mode switch is the person's own choice, not a card's.
  function askMode() {
    if (draft.kind === 'build') draft.starter = undefined
    ask()
  }

  function example(prompt: string) {
    ask()
    draft.starter = undefined
    restore(prompt)
  }

  // A card sets what this chat begins with. Choosing it again takes it back.
  function choose(key: StarterKey) {
    if (busy || pending) return
    const next = draft.starter === key ? undefined : starterCard(ws.role, ws.project!.role === 'admin', key)
    ask()
    draft.starter = next?.key
    if (next) {
      draft.kind = next.build ? 'build' : 'ask'
      draft.selection = { workload: next.workload }
      draft.choseLead = true
    }
    capture()
    input.focus()
  }
</script>

{#if ws.runs.length}
  <Transcript {restore} canRestore={!busy && !ws.question && !draft.prompt.trim()}/>
{:else}
  <div class="start">
    <div class="intro">
      <div class="art"><Stack/></div>
      {#if preview || pending?.sprint_go}
        <h2>Start a sprint</h2>
        <p>PLN plans · DEV builds · REV reviews · PLN reports</p>
      {:else}
      <h2>What are we working on?</h2>
      <p>{canManage ? 'Ask a question or have ADM set up dev.' : unset ? 'New project? ADM, your project admin chat, can walk you through setup.' : descriptions[ws.role]}</p>
      {#if !compact.current || !draft.prompt.trim()}
        <StarterCards role={ws.role} admin={ws.project!.role === 'admin'} chosen={card?.key} {choose} disabled={busy || !!pending}/>
        <div class="preset-note row">
          <span class="small dim">Pick one, or just write.</span>
          <button class="link" onclick={() => ws.navigate({ tab: 'Settings', settings: 'presets', preset: draft.selection.workload })}>Edit presets</button>
        </div>
      {/if}
      {#if !compact.current || !draft.prompt.trim()}
        <div class="examples row wrap">
          {#if unset}
            <Button variant="primary" onclick={() => setupDraft()}>
              <Shield size={15}/>{hasDraft('ADM') ? 'Open ADM draft' : 'Set up dev with ADM'}
            </Button>
          {/if}
          {#if ws.role !== 'PLN'}
            <Button onclick={() => example(prompts[ws.role as keyof typeof prompts])} disabled={!!draft.prompt.trim()}>
              <MessageCircleQuestionMark size={15} class="accent"/>
              {{ DEV: 'Explain this repo', ADM: 'Suggest checks', REV: 'Review latest commit' }[ws.role]}
            </Button>
          {/if}
        </div>
      {/if}
      {/if}
    </div>
  </div>
{/if}

{#if !ws.question}<QuestionDock questions={projectQuestions} role={ws.role} conversation={ws.thread?.id}/>{/if}
<div class="composer" hidden={!!ws.question}>
  <div class="inner">
    {#if ws.thread}<ChatStatus cid={ws.thread.id} version={ws.data} newChat={() => ws.newChat(ws.role)}/>{/if}
    {#if pending && !busy}
      <RetrySubmission request={pending} {disabled} {original} changed={draft.prompt.trim() !== original}
        retry={send} discard={() => { delete ws.pending[key]; draft.error = '' }}/>
    {:else if draft.error}<p class="alert" role="alert">{draft.error}</p>{/if}
    {#if granted}<p class="dim small" role="status">{granted}</p>
    {:else if refusedDev && !busy}
      <div class="row wrap small"><button class="link" disabled={ws.stale} onclick={() => allowDev()}>Let ADM tell DEV</button><span class="dim">once, in the next 30 minutes</span></div>
    {/if}
    {#if canManage && devSetup.current && !devSetup.paused}
      <div class="row wrap small">
        <button class="link" onclick={() => devSetup.back()}>Back to draft</button>
        <button class="link" onclick={() => ws.navigate({tab: 'Admin', admin: 'Environments'})}>Environments</button>
      </div>
    {/if}
    {#if changedDraft}
      <div class="row wrap notice small" role="status">
        <span class="grow">Settings changed. Check the latest choices.</span>
        <button class="link" disabled={ws.stale} onclick={capture}>Use current settings</button>
      </div>
    {/if}
    {#if blocked}
      <div class="row wrap notice small">
        <div class="grow"><DevSetup drive={review?.live_drive}/></div>
        <button class="link" onclick={() => change(() => draft.review = null)}>Direct this time</button>
      </div>
    {/if}
    {#if wakeBlocked}
      <div class="row wrap notice small" role="status">
        <span class="grow">Job wake needs a Direct Build.</span>
        <button class="link" onclick={() => change(() => draft.wake = false)}>Turn off wake</button>
      </div>
    {/if}
    {#if helpersChanged}
      <div class="row wrap notice small" role="status">
        <span class="grow">Models changed. Check Mixed helpers before sending.</span>
        <button class="link" onclick={() => change(() => draft.helpers = null)}>Remove helpers</button>
      </div>
    {/if}
    {#if paused}<p class="notice small" role="status">{ws.project!.dev} is paused for maintenance. New builds can’t start. Ask is still available.</p>{/if}
    {#if retarget && !busy}
      <div class={['row wrap notice small', {moved: !!(live && unit)}]} role="status">
        <span class="grow">{draft.target === 'access-changed' ? 'Your text is here.'
          : repairing ? 'DEV is repairing the candidate. Your earlier draft is here.'
          : running && stage && !live ? 'Live input closed. Your draft is here.'
          : live && unit ? 'DEV moved to another unit.'
          : running ? 'A different turn is active.' : draft.target?.startsWith('live/') ? 'The turn ended. Your draft is here.' : 'This chat has a newer reply.'}</span>
        {#if !running || live}
          <button class="link" disabled={ws.stale} onclick={moveDraft}>{repairing ? 'Use for repair' : live && unit ? 'Use for ' + unitLabel(unit.id, live.delivery?.units) : running ? 'Use for this turn' : 'Use as next message'}</button>
        {/if}
      </div>
    {/if}
    {#if latest?.question && !preview && !pending?.sprint_go}
      <div class="reply-note row small">
        <MessageCircleQuestionMark size={16} class="accent"/>
        <span>Check the scope. Sending starts a new paid {draft.kind === 'ask' ? 'Ask' : 'Build'} turn.
          {#if latest.delivery}The previous review stays stopped.{/if}
        </span>
      </div>
    {/if}
    <div class={['box', {live: !!live || !!preview}]}>
      {#if preview}
        <SprintPreview {preview} {changed} {busy} refresh={() => {
          draft.sprint!.snapshot = preview!.snapshot
          draft.error = ''
          input.focus()
        }}/>
      {/if}
      <textarea bind:this={input} value={draft.prompt} oninput={e => edit(e.currentTarget.value, e.isTrusted)} rows="2" disabled={busy}
        aria-describedby={preview ? 'sprint-preview' : undefined}
        placeholder={running && stage && !live ? 'Draft a message for later…' : repairing ? 'Steer DEV during the repair…'
          : running ? 'Steer ' + ws.role + ' while it works…' : latest?.question ? 'Reply to ' + ws.role + '…'
          : card?.opening ? 'Say more, or just send…'
          : canManage ? 'Ask ADM, or tell it what to set up or check…'
          : draft.kind === 'ask' ? 'Ask ' + ws.role + ' about this project…' + (team ? ' Or type /sprint #42' : '') : 'Describe the change for DEV…'}
        aria-label="Message" onkeydown={e => {
          if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
            e.preventDefault()
            if (!e.repeat && !pending) void send()
          }
        }}></textarea>
      <div class="controls row">
        {#if running}
          <div class="grow row small live-status" role="status">
            {#if live && provider}
              <Radio size={16} class="accent"/>
              <span class="accent">{ws.stale ? 'Last active' : 'Live'} · {providers[provider]}{repairing ? ' · DEV repair ' + (round! - 1) : unit ? ' · ' + unitLabel(unit.id, live.delivery?.units) : ''}</span>
              {#if provider === 'claude' || provider === 'opencode'}
                <span class="mode interrupt dim">Interrupt and continue in this session</span>
              {:else}
                <span class="mode dim">Update this turn</span>
              {/if}
            {:else}
              <span class="dim">{latest?.status === 'queued' ? 'Waiting for an agent' : latest && stage ? outcome(latest).label + ' · Input closed' : 'Live input unavailable'}</span>
            {/if}
          </div>
          <Button variant="primary" class="steer" disabled={disabled || !live} onclick={send}
            aria-label="Steer agent" title="Update the active agent (Enter)">Steer <Send size={16}/></Button>
        {:else if preview}
          {#if preview.request || (preview.presetIssue && preview.presetIssue === preview.issue && preview.feature)}
            <button class="link small" disabled={busy || changed || ws.stale}
              onclick={() => sprint = { feature: preview!.feature, drive: preview!.drive, pin: preview!.pin }}>Customize</button>
            <span class="mode dim">New DEV chat</span>
          {/if}
          <Button variant="primary" class="launch" aria-label="Send message" title="Start sprint (Enter)"
            {disabled} onclick={send}><Play size={14}/>{busy ? 'Starting…' : 'Start sprint'}</Button>
        {:else}
        <Segmented label="Chat mode">
          <button aria-pressed={draft.kind === 'ask'} onclick={askMode} disabled={!canBuild || busy || !!pending}
            title="Investigate without editing files"><MessageCircleQuestionMark size={14}/> Ask</button>
          {#if canBuild}
            <button aria-pressed={draft.kind === 'build'} onclick={authorizeBuild}
              title="Edit an isolated worktree"><Pickaxe size={14}/> Build</button>
          {/if}
        </Segmented>
        <small class="mode dim grow">{canManage ? 'Can change dev settings' : draft.kind === 'ask' ? 'No file edits' : 'Separate worktree'}</small>
        {#if ws.role === 'PLN' && team}
          <Button size="sm" class="sprint" disabled={busy || retarget || ws.stale || !!pending} onclick={() => sprint = {}}>
            <Play size={12}/><span>{launchKinds.sprint.start}</span>
          </Button>
        {/if}
        <Button variant="primary" round class="send" aria-label="Send message" title="Send message (Enter)"
          disabled={disabled || !!pending} onclick={send}>
          <Send size={20} strokeWidth={2.2}/>
        </Button>
        {/if}
      </div>
    </div>
    {#if !preview && !pending?.sprint_go}
    <div class={['meta row', { build }]} inert={busy}>
      {#if running}<span class="dim">Next</span>{/if}
      <ModelPicker role={ws.role} action={draft.kind === 'build'} bind:selection={() => draft.selection, select} previous={ws.runs.at(-1)}/>
      {#if build}
        <div class="extras row wrap">
          {#if assignment.custom && !pending}
            <button class="link" title="Restore delivery defaults for this Build" onclick={defaults}>Use defaults</button>
          {/if}
          {@render helpers()}
          <button class="link" aria-label="Review and Live drive" aria-pressed={!!review}
            aria-describedby="delivery-choice"
            disabled={busy || !!pending || draft.wake} onclick={() => reviewOptions = true}>
            <span id="delivery-choice">
              {#if review}
                Quality · REV · {providers[review.reviewer.expected.provider]}{review.live_drive ? ' · Live drive' : ''} · {review.repairs ? 'About ' + turnCount(review.repairs, false) : 'Up to 2'} turns
              {:else}
                Direct · Review &amp; Live drive
              {/if}
            </span>
          </button>
          {#if !review}
            {@render wake()}
            {#if draft.wake}<span class="dim">Turn off wake to review</span>{/if}
          {/if}
        </div>
      {:else}
        {#if canChoose}<div class="extras row wrap">{@render helpers()}{@render wake()}</div>{/if}
        <span class="shortcut">{running ? 'Model changes apply to the next turn' : 'Enter to send · Shift + Enter for a new line'}</span>
      {/if}
    </div>
    {/if}
  </div>
</div>

{#snippet helpers()}
  {#if canChoose}
    <button class="link helpers" aria-label="Mixed helpers" aria-pressed={!!mixed} aria-haspopup="dialog"
      disabled={busy || retarget || ws.stale} onclick={() => helperOptions = true}>
      Mixed helpers
    </button>
  {/if}
{/snippet}

{#snippet wake()}
  <JobWake role={ws.role} compact bind:checked={() => draft.wake, value => change(() => draft.wake = value)} disabled={busy || !!pending}/>
{/snippet}

{#if helperOptions && canChoose}
  <Deferred label="Mixed helpers" load={() => import('./MixedHelpers.svelte')} close={() => helperOptions = false}>
    {#snippet children(MixedHelpers)}
      <MixedHelpers role={ws.role} ask={!build} current={mixed} close={() => helperOptions = false}
        apply={choices => { change(() => draft.helpers = choices ?? null); helperOptions = false }}/>
    {/snippet}
  </Deferred>
{/if}

{#if reviewOptions && build}
  <BuildReview selection={draft.selection} current={review} mixed={!!mixed} linked={!!(ws.thread ? latest?.feature_id : ws.route.context)}
    close={() => reviewOptions = false}
    apply={choice => { change(() => { draft.review = choice ?? null; draft.wake = false }); reviewOptions = false }}/>
{/if}

{#if sprint}
  <LaunchForm
    conversation={sprint.feature || ws.role !== 'DEV' ? undefined : ws.thread?.id} featureId={sprint.feature?.id ?? (ws.thread ? latest?.feature_id : ws.route.context)}
    initialScope={sprint.feature ? featureScope(sprint.feature) : draft.prompt} initialLead={sprint.feature ? sprint.pin?.DEV
      : ws.role === 'DEV' && (ws.thread || draft.choseLead || !ws.data!.delivery_defaults?.sprint) ? draft.selection : undefined}
    initialReviewer={sprint.pin?.REV} initialPlanner={sprint.pin?.PLN}
    initialDrive={sprint.drive} close={() => sprint = undefined}
    submitted={() => { draft.review = undefined; draft.helpers = undefined; draft.wake = false; edit('') }}/>
{/if}

<style>
  .start { flex: 1; display: flex; min-height: 0; padding: 12px var(--gutter); overflow-y: auto }
  .intro { margin: auto; text-align: center; padding-bottom: 14px; width: min(100%, 920px); min-width: 0 }
  .art { width: 180px; margin: 0 auto 6px }
  .intro h2 { font-weight: 580; font-size: clamp(22px, 2vw, 26px) }
  .intro p { color: var(--dim); margin: 10px 0 20px; font-size: 13.5px }
  .preset-note { justify-content: center; gap: 14px; margin: 8px 0 20px }
  .examples { justify-content: center; gap: 10px }
  .composer { padding: 8px var(--gutter) 14px; overflow-y: auto }
  .notice .link, .live-status { max-width: 100%; overflow-wrap: anywhere; white-space: normal; text-align: left }
  .moved .grow { flex-basis: 100% }
  .reply-note { color: var(--soft); margin: 0 3px 8px }
  .alert, .notice { margin-bottom: 6px }
  .notice { padding: 6px 4px; color: var(--amber); overflow-wrap: anywhere }
  .box { border: 1px solid var(--line); background: var(--panel); border-radius: 14px; padding: 14px 14px 12px 16px; box-shadow: var(--lit), var(--lift-2) }
  .box:focus-within { border-color: var(--blue-edge) }
  .box.live { border-color: var(--blue-edge) }
  textarea { min-height: 52px; max-height: min(250px, 24dvh); padding: 2px 4px; background: transparent; border: 0; resize: none; font-size: 14px; box-shadow: none }
  .controls { gap: 12px; margin-top: 8px }
  .controls :global(.send), .controls :global(.launch) { margin-left: auto }
  .controls :global(.steer), .controls :global(.launch) { min-height: 34px }
  .meta { font-size: 11px; color: var(--faint); padding: 5px 2px 0; gap: 5px }
  .meta.build { justify-content: space-between; flex-wrap: wrap }
  .extras { column-gap: 14px; row-gap: 1px }
  .extras .link { max-width: 100%; text-align: left; min-height: 28px; font-size: 12px; white-space: normal }
  .helpers[aria-pressed=true] { border-radius: 6px; background: var(--selection); padding-inline: 8px }
  .shortcut { flex: none; margin-left: auto }
  .mode { font-size: 11.5px }
  /* The mode stays readable while a turn is in flight: only the choice is locked. */
  .controls :global(.segments button:disabled) { opacity: 1 }
  @media (max-height: 760px) {
    .art { display: none }
    .intro { padding: 8px 0 }
  }
  @media (max-width: 1000px) {
    .mode, .shortcut { display: none }
    .live-status { flex-wrap: wrap; row-gap: 2px }
    .mode.interrupt { display: block; flex-basis: 100% }
    .controls :global(.sprint) { margin-left: auto }
    .controls :global(.sprint + .send) { margin-left: 0 }
  }
  @media (max-width: 600px) {
    textarea { font-size: 16px }
    .controls :global(.sprint) { display: none }
    .controls :global(.sprint + .send) { margin-left: auto }
    .composer { padding-bottom: max(8px,env(safe-area-inset-bottom)) }
    .box { padding: 9px }
    .controls { gap: 7px }
    .controls :global(.segments button) { padding: 6px 8px }
    .intro p { max-width: 290px; margin: 8px auto 16px }
    .art { width: 125px }
    .intro:has(.preset-note) .art { display: none }
    .preset-note { margin: 4px 0 12px }
    .meta { padding-top: 5px }
    .extras { column-gap: 10px }
    .notice > .grow:has(:global(.setup)) { display: contents }
    .notice:has(:global(.setup)) { row-gap: 0 }
    .notice :global(.setup) { display: contents }
    .notice :global([role=tooltip]) { flex-basis: 100% }
    .intro { padding: 4px 0 }
  }
  @media (max-width: 365px) {
    .extras .link { font-size: 11px }
    .controls :global(.sprint svg), .controls :global(.segments button svg) { display: none }
  }
</style>
