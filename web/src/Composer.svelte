<script lang="ts">
  import { untrack, tick } from 'svelte'
  import Send from '@lucide/svelte/icons/arrow-up'
  import Pickaxe from '@lucide/svelte/icons/pickaxe'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import Play from '@lucide/svelte/icons/play'
  import Shield from '@lucide/svelte/icons/shield'
  import Radio from '@lucide/svelte/icons/radio'
  import { active, api, ApiError, historyStats, message, type Run } from './api'
  import AttachLine from './AttachLine.svelte'
  import AttachTiles from './AttachTiles.svelte'
  import { attachments, intake, queued } from './attach.svelte'
  import QuickStart from './QuickStart.svelte'
  import { giveBack, quickDraft, type Lent } from './quickStart.svelte'
  import { draftScope, workspace as ws } from './workspace.svelte'
  import { used } from './projectOrder'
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
  import { matchFeatures, sprintCommand } from './sprintGo'
  import { mergeCommand } from './merge'
  import { allowCommand } from './roleMessages'
  import { sprintPreview } from './sprintPreview'
  import { featureScope, type Feature } from './planning'
  import RetrySubmission from './RetrySubmission.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import InstructionFiles from './InstructionFiles.svelte'
  import StarterCards from './StarterCards.svelte'
  import { openingOf, starterCard, withSkill, type StarterCard } from './starters'
  import { nextLead } from './nextLead.svelte'
  import { compact, fitChat } from './viewport.svelte'
  import { initialSelection, models, providers, sameLead, type Selection } from './models.svelte'
  import ChatStatus from './ChatStatus.svelte'
  import { Button, Segmented } from './lib/ui'
  import QuestionDock from './QuestionDock.svelte'
  import { projectQuestions } from './questions.svelte'
  import type { Question } from './questions'

  let sprint = $state<{ feature?: Feature; drive?: boolean; pin?: Partial<Record<'DEV'|'REV'|'PLN', Selection>> }>()
  let reviewOptions = $state(!!devSetup.paused?.review)
  let helperOptions = $state(false)
  const scope = draftScope(ws.data!)
  const key = draftKey(ws.role, ws.thread?.id, ws.route.context)
  ws.drafts[key] ??= {
    kind: ws.thread?.kind === 'build' ? 'build' : 'ask', prompt: '',
    selection: initialSelection(ws.role, ws.previous), last: ws.previous?.id,
  }
  const draft = untrack(() => ws.drafts[key])
  const files = untrack(() => attachments(key, ws.project!.id))
  let dropping = $state(false)
  let told = $state(false)
  // The model choice, open over a chat that was just asked for.
  let choosing = $state(false)
  let quickAnchor = $state<HTMLHeadingElement>()
  // The quick start whose dialog is open.
  let quick = $state.raw<{ card: StarterCard; lent: Lent } & ReturnType<typeof quickDraft>>()
  const arriving = untrack(() => !ws.thread && performance.now() - ws.opened < 1000)
  // A new chat takes what is typed from the first key on. On a phone that would raise the keyboard over the cards.
  $effect(() => {
    if (performance.now() - ws.opened < 1000 && untrack(() => !ws.thread && !compact.current)) input?.focus({ preventScroll: true })
  })
  // Not over words or files already there, or a draft that brought its own task.
  $effect(() => {
    if (!ws.asked) return
    untrack(() => {
      ws.asked = false
      choosing = !ws.thread && !draft.prompt.trim() && !draft.starter && !draft.busy && !ws.pending[key] && !files.items.length
    })
  })
  $effect(() => {
    const last = ws.previous
    // Continue changes the model on the same row, without a new turn id.
    const previous = draft.selection.previous
    const moved = last && previous?.id === last.id && !sameLead(previous, last)
    if (last?.id === draft.last && !moved) return
    helperOptions = false
    draft.last = last?.id
    if (draft.choseLead || draft.busy) return
    const empty = !draft.prompt.trim() && !draft.snapshot
    if (!empty && !moved) return
    // Follow the same turn's lead without accepting unrelated settings changes.
    const current = draft.snapshot && draft.snapshot === assignment.snapshot
    draft.selection = initialSelection(ws.role, last)
    if (current) draft.snapshot = assignment.snapshot
    if (empty && last?.kind === 'ask') draft.kind = 'ask'
  })
  let busy = $derived(!!draft.busy)
  let pending = $derived(ws.pending[key])
  let original = $derived(pending?.sprint_go ? draft.retryText : pending?.prompt)
  let input: HTMLTextAreaElement = $state()!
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
  // An upload can be the entire message. Keep its original recipient even if
  // a different stage opens while the browser is waiting for the upload.
  $effect(() => {
    if (!draft.prompt.trim()) {
      if (files.ready.length) draft.target ??= target
      else draft.target = undefined
    }
  })
  let retarget = $derived((!!draft.prompt.trim() || !!files.ready.length) && draft.target !== undefined && draft.target !== target)
  let sprintDetail = $state.raw<Feature>()
  let sendAfterCriteria = $state<string>()
  $effect(() => {
    if (!draft.sprint || running || pending || retarget) return
    const matches = matchFeatures(draft.sprint.command.selector, ws.plan.features)
    if (matches.length !== 1) return
    const { id, revision } = matches[0]
    if (untrack(() => sprintDetail?.id === id && sprintDetail.revision === revision)) return
    const controller = new AbortController()
    ws.getFeature(id, controller.signal).then(feature => {
      if (!controller.signal.aborted) sprintDetail = feature
    }).catch(e => { if (!controller.signal.aborted) draft.error = message(e) })
    return () => controller.abort()
  })
  let preview = $derived(draft.sprint && !running && !pending && !retarget ?
    sprintPreview(draft.sprint.command, draft.selection, sprintDetail) : undefined)
  let changed = $derived(!!preview && draft.sprint?.snapshot !== preview.snapshot)
  let build = $derived(!running && !preview && draft.kind === 'build')
  let paused = $derived(build && !pending && ws.project!.dev_paused)
  let assignment = $derived(chatAssignment(draft))
  let review = $derived(build ? assignment.review : undefined)
  const reviewer = nextLead(() => review && { primary: review.reviewer.expected, fallback: review.reviewer.expected_fallback })
  let changedDraft = $derived(!running && !preview && !pending && !retarget && !!draft.snapshot && draft.snapshot !== assignment.snapshot)
  let card = $derived(ws.thread || running || preview || pending ? undefined : starterCard(ws.role, ws.project!.role === 'admin', draft.starter))
  let opening = $derived(openingOf(card))
  let filled = $derived(!!pending || !!draft.prompt.trim() || !!card || !!files.ready.length)
  let blocked = $derived(build && !pending && assignment.blocked)
  let lead = $derived(models.resolve(ws.role, draft.selection))
  let canBuild = $derived(ws.role === 'DEV')
  let canManage = $derived(ws.role === 'ADM' && ws.project!.role === 'admin')
  let unset = $derived(canBuild && ws.project!.role === 'admin' && !ws.project!.verify)
  let canChoose = $derived(!running && !preview && !pending)
  let mixed = $derived(canChoose ? assignment.mixed : undefined)
  // Before Codex registered all presets, the tool knew only the original selection.
  let prior = $derived(ws.runs.filter(run => historyStats(run.context_stats)).at(-1))
  let registered = $derived(prior?.provider === 'codex' && lead.provider === 'codex' && prior.model === lead.expected.model
    ? historyStats(prior.context_stats)?.codex_presets ?? prior.mixed_helpers?.choices.map(c => c.workload) ?? []
    : undefined)
  let needsChat = $derived(mixed?.some(c => registered && !registered.includes(c.workload)))
  let helpersChanged = $derived(needsChat || (mixed && assignment.helpersChanged))
  let cannotSend = $derived((!running && !ws.available) || busy || ws.stale || paused || retarget || !filled || !!blocked || changedDraft ||
    !!helpersChanged || (pending ? running || draft.prompt.trim() !== original :
      preview ? !preview.request || changed : !running && !!lead.issue))
  let disabled = $derived(cannotSend || !!preview?.loading)
  $effect(() => {
    if (!sendAfterCriteria) return
    if (!preview || preview.snapshot !== sendAfterCriteria || cannotSend || ws.question || draft.error) {
      sendAfterCriteria = undefined
    } else if (!preview.loading) {
      sendAfterCriteria = undefined
      untrack(() => void send())
    }
  })
  let team = $derived(ws.project!.mode !== 'solo')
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
      draft.selection = initialSelection(ws.role, ws.previous)
    } catch (e) {
      draft.error = message(e)
    } finally { finish() }
  }

  function select(selection: Selection) {
    if (latest?.resume_ms && !latest.delivery && selection.model && !draft.prompt.trim() && !busy) return void carryOn(selection)
    change(() => {
      draft.selection = selection
      draft.choseLead = draft.picked = true
    })
  }

  function defaults() {
    change(() => draft.review = draft.helpers = undefined)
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
    if (value !== draft.prompt) sendAfterCriteria = undefined
    if (!value.trim()) {
      if (draft.prompt.trim()) draft.helpers = undefined
      if (!files.ready.length) draft.target = undefined
      draft.snapshot = undefined
    } else {
      if (draft.target === undefined) draft.target = target
      if (!draft.snapshot && !running) capture()
    }
    if (draft.prompt.trim() !== value.trim()) draft.update = undefined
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

  let canRestore = $derived(!busy && !pending && !ws.question && !draft.prompt && !files.items.length && !files.looking)
  function restore(body: string) {
    if (!canRestore) return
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

  // Comments of a redline, once the viewer it was drawn in is closed. A draft there is kept.
  $effect(() => {
    const text = queued[key]
    if (!text || !input || ws.route.output || busy || pending) return
    untrack(() => {
      delete queued[key]
      move(text)
    })
  })

  function moveDraft() {
    if (ws.role === 'ADM') ask()
    delete ws.pending[key]
    if (running) {
      draft.literal = true
      draft.sprint = undefined
    }
    if (draft.selection.previous && draft.selection.previous.id !== ws.previous?.id) {
      draft.selection = initialSelection(ws.role, ws.previous)
    }
    draft.target = target
    capture()
    draft.update = undefined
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
    const update = draft.update
    if (update && ws.runs.some(run => run.id === update.run && run.inputs.some(item => item.id === update.id))) {
      draft.update = undefined
      files.sent(update.files)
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
      files.sent(request.files ?? [])
      if (unchanged) {
        draft.helpers = undefined
        draft.review = undefined
        edit('')
      }
    }
  })

  async function steer(run: Run, prompt: string) {
    // Keep this ID across network retries. A late response must never
    // overwrite a new draft typed after seeing the original receipt.
    const ids = files.ids
    const retry = draft.update
    const id = retry?.run === run.id && String(retry.files) === String(ids) ? retry.id : crypto.randomUUID()
    draft.update = { id, run: run.id, files: ids }
    used(ws.data!.user, ws.project!.id)
    try {
      await api('/runs/' + run.id + '/steer', { id, body: prompt, files: ids.length ? ids : undefined, stage: run.delivery?.stage,
        round: run.delivery ? liveRound(run.delivery) : undefined, unit: activeUnit(run.delivery)?.id }, AbortSignal.timeout(15_000))
      files.sent(ids)
      if (draft.update?.id !== id) return
      draft.update = undefined
      edit('')
    } catch (e) {
      if (draft.update?.id !== id) return
      draft.error = e instanceof ApiError && e.status < 500 ? message(e) :
        'Couldn’t confirm delivery. Retry the same update to avoid sending it twice.'
    }
    finish()
    void ws.refresh()
  }

  let granted = $state('')
  // The operator's own permission for ADM to write to DEV once: the button
  // after ADM was refused, or `allow adm dev` typed here. Never a model's.
  let refusedDev = $derived(ws.role === 'ADM' && !!latest?.context_stats?.asks_dev)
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
    if (cannotSend || ws.question || (running && !live)) return
    if (preview?.loading) {
      sendAfterCriteria = preview.snapshot
      return
    }
    if (draft.sprint && !pending && !preview?.request) return
    if (!draft.prompt.trim() && opening && !files.ready.length) edit(opening)
    if (files.busy || files.looking) {
      // Sent with an upload still under way: it goes as soon as the file is there.
      draft.busy = true
      const all = await files.settled()
      draft.busy = false
      if (!all || disabled) return finish()
    }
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
    const ids = files.ids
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
      const created = await ws.send(key, pending ?? { ...preview?.request ?? { ...assignment.fields, prompt }, files: ids.length ? ids : undefined })
      files.sent(ids)
      if (submitted === draft.selection && !preview) {
        draft.choseLead = false
        if (!creating && latest?.id !== prior) draft.selection = initialSelection(ws.role, ws.previous)
      }
      draft.helpers = undefined
      draft.review = undefined
      if (creating) {
        delete ws.drafts[key]
        // What was refused stays in sight, in the chat that just began.
        if (created) attachments(scope + created, files.project).from(files)
      }
      edit('')
    } catch (e) {
      // Only the frozen retry may use an unconfirmed permission.
      if (ws.pending[key]) draft.helpers = undefined
      draft.error = message(e)
    } finally { finish() }
  }

  // Until the person picks one, a new chat's preset follows its mode. A Build
  // starts as a quick fix, with that size's delivery default.
  function follow(kind: 'ask' | 'build') {
    if (!ws.thread && !draft.picked) draft.selection = { workload: kind === 'build' ? 'quick' : 'question' }
  }

  function ask() {
    if (draft.kind === 'build') follow('ask')
    draft.kind = 'ask'
    draft.review = draft.helpers = undefined
    capture()
  }

  function authorizeBuild() {
    if (!canBuild || busy || pending || draft.kind === 'build') return
    change(() => {
      follow('build')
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

  function choose(next: StarterCard) {
    if (busy || pending) return
    if (typeof next.opens === 'object' && 'opening' in next.opens) {
      // It fills the box. Choosing it again takes it back.
      const again = draft.starter === next.key
      ask()
      begins(next)
      if (again) draft.starter = undefined
      capture()
      input.focus()
      return
    }
    const words = draft.prompt.trim()
    if (next.opens === 'now') return void start(next, withSkill(next, words))
    // What stands in the box goes along into the dialog, and comes back when that is closed.
    const opened = quickDraft(key, next.key)
    const lent = { own: opened.draft.text.trim(), words, literal: !!draft.literal, files: files.items.map(i => i.key) }
    if (words) {
      opened.draft.text = [lent.own, words].filter(Boolean).join('\n\n')
      edit('')
    }
    ask()
    draft.starter = undefined
    opened.files.from(files)
    quick = { card: next, lent, ...opened }
  }

  // The project's own instruction files, from the line under the ADM cards.
  function bring() {
    const next = starterCard('ADM', true, 'read-instructions')!
    if (draft.starter === next.key) input.focus()
    else choose(next)
  }

  function begins(next: StarterCard) {
    draft.feature = undefined
    // A model the person picked for this chat stays; another card's does not.
    if (draft.starter ? draft.starter !== next.key : !draft.choseLead) draft.selection = { workload: next.workload }
    draft.starter = next.key
    draft.kind = next.build ? 'build' : 'ask'
    draft.choseLead = true
  }

  // A quick start goes the way of every message. When something is in the way, it waits in the box, which says what.
  async function start(next: StarterCard, words: string, feature?: string) {
    ask()
    begins(next)
    draft.feature = feature
    edit(words)
    draft.literal = !!words
    draft.sprint = undefined
    capture()
    await tick()
    if (disabled) input.focus()
    else await send()
  }

  async function begin() {
    const { card, draft: saved, files: added, drop } = quick!
    files.from(added)
    const words = saved.text.trim()
    const spec = card.key === 'start-sprint' ? saved.pick : undefined
    drop()
    quick = undefined
    await start(card, words, spec)
  }

  async function leave() {
    const { card, draft: saved, files: added, lent } = quick!
    const at = card.key
    const { box, card: own } = giveBack(saved.text, lent)
    saved.text = own
    if (box) edit(box, !lent.literal)
    files.from(added, lent.files)
    quick = undefined
    await tick()
    document.querySelector<HTMLElement>('[data-start="' + at + '"]')?.focus({ preventScroll: true })
  }
</script>

{#if ws.runs.length}
  <Transcript {restore} {canRestore}/>
{:else}
  <div class={['start', { arriving }]}>
    <div class="intro">
      <div class="art"><Stack {arriving}/></div>
      {#if preview || pending?.sprint_go}
        <h2>Start a sprint</h2>
        <p>PLN plans · DEV builds · REV reviews · PLN reports</p>
      {:else}
      <h2 bind:this={quickAnchor}>What are we working on?</h2>
      <p>{unset && ws.role !== 'ADM' ? 'New project? ADM, your project admin chat, can walk you through setup.' : ws.role === 'REV' ? 'Run an audit, or just write.' : 'Pick a start, or just write.'}</p>
      {#if !compact.current || !draft.prompt.trim()}
        <StarterCards role={ws.role} chosen={card?.key} {choose} disabled={busy || !!pending || ws.stale}/>
        <div class="preset-note row">
          {#if unset}
            <Button variant="primary" onclick={() => setupDraft()}>
              <Shield size={15}/>{hasDraft('ADM') ? 'Open ADM draft' : 'Set up dev with ADM'}
            </Button>
          {/if}
          <button class="link" onclick={() => ws.navigate({ tab: 'Settings', settings: 'presets', preset: draft.selection.workload })}>Edit presets</button>
        </div>
      {/if}
      {#if canManage}<div class={{ away: !!draft.prompt.trim() }}><InstructionFiles {bring}/></div>{/if}
      {/if}
    </div>
  </div>
{/if}

{#if !ws.question}<QuestionDock questions={projectQuestions} role={ws.role} conversation={ws.thread?.id}/>{/if}
<div class="composer" hidden={!!ws.question}>
  <div class="inner">
    {#if !ws.available && !running}
      <p class="notice small" role="status">This agent is unavailable. You can still read this chat and keep your draft.</p>
    {/if}
    {#if ws.thread && ws.available}<ChatStatus cid={ws.thread.id} version={ws.here('chat')} newChat={() => ws.askNewChat(ws.role)}/>{/if}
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
    {#if helpersChanged}
      <div class="row wrap notice small" role="status">
        <span class="grow">{needsChat ? 'These presets need a new Codex chat.' : 'Models changed. Check Subagents before sending.'}</span>
        <button class="link" onclick={() => change(() => draft.helpers = null)}>Remove presets</button>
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
    <div class={['box', {live: !!live || !!preview, dropping}]} {@attach intake(() => document.querySelector('dialog[open]') || ws.question || busy ? undefined : files, on => dropping = on)}>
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
          : opening ?? (card ? 'Say more, or just send…'
          : canManage ? 'Ask ADM, or tell it what to set up or check…'
          : draft.kind === 'ask' ? 'Ask ' + ws.role + ' about this project…' + (team ? ' Or type /sprint #42' : '') : 'Describe the change for DEV…')}
        aria-label="Message" onkeydown={e => {
          if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
            e.preventDefault()
            if (!e.repeat && !pending) void send()
          }
        }}></textarea>
      <AttachTiles {files} {told}/>
      <div class="controls row">
        {#if running}
          <div class="row small live-status" role="status">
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
          {@render attach()}
          <Button variant="primary" class="steer" disabled={disabled || !live} onclick={send}
            aria-label="Steer agent" title="Update the active agent (Enter)">Steer <Send size={16}/></Button>
        {:else if preview}
          {#if preview.request || (preview.presetIssue && preview.presetIssue === preview.issue && preview.feature)}
            <button class="link small" disabled={busy || preview.loading || changed || ws.stale}
              onclick={() => sprint = { feature: preview!.feature, drive: preview!.drive, pin: preview!.pin }}>Customize</button>
            <span class="mode dim">New DEV chat</span>
          {/if}
          {@render attach()}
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
        {@render attach()}
        {#if ws.role === 'PLN' && team && ws.thread}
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
      <ModelPicker role={ws.role} bind:selection={() => draft.selection, select} previous={ws.previous}
        bind:editing={choosing} picked={() => void tick().then(() => input?.focus())}/>
      {#if build}
        <div class="extras row wrap">
          {#if assignment.custom && !pending}
            <button class="link" title="Restore delivery defaults for this Build" onclick={defaults}>Use defaults</button>
          {/if}
          {@render helpers()}
          <button class="link" aria-label="Review and Live drive" aria-pressed={!!review}
            aria-describedby="delivery-choice"
            disabled={busy || !!pending} onclick={() => reviewOptions = true}>
            <span id="delivery-choice">
              {#if review}
                Quality · REV · {providers[(reviewer.value?.lead ?? review.reviewer.expected).provider]}{review.live_drive ? ' · Live drive' : ''} · {review.repairs ? 'About ' + turnCount(review.repairs, false) : 'Up to 2'} turns
              {:else}
                Direct · Review &amp; Live drive
              {/if}
            </span>
          </button>
        </div>
      {:else}
        {#if canChoose}<div class="extras row wrap">{@render helpers()}</div>{/if}
        <span class="shortcut">{running || !canChoose ? '' : (canManage ? 'Can change dev settings' : 'No file edits') + ' · '}{running ? 'Model changes apply to the next turn' : 'Enter to send' + (canManage && !running ? '' : ' · Shift + Enter for a new line')}</span>
      {/if}
    </div>
    {/if}
  </div>
</div>

{#snippet attach()}
  <AttachLine {files} {dropping} disabled={busy || !!pending} ontold={() => told = true}/>
{/snippet}

{#snippet helpers()}
  {#if canChoose}
    <button class="link helpers" aria-label="Subagents" aria-pressed={!!mixed} aria-haspopup="dialog"
      disabled={busy || retarget || ws.stale} onclick={() => helperOptions = true}>
      Subagents
    </button>
  {/if}
{/snippet}

{#if helperOptions && canChoose}
  <Deferred label="Subagents" load={() => import('./MixedHelpers.svelte')} close={() => helperOptions = false}>
    {#snippet children(MixedHelpers)}
      <MixedHelpers role={ws.role} ask={!build} current={mixed} {registered} close={() => helperOptions = false}
        apply={choices => { change(() => draft.helpers = choices ?? null); helperOptions = false }}/>
    {/snippet}
  </Deferred>
{/if}

{#if reviewOptions && build}
  <BuildReview selection={draft.selection} current={review} mixed={!!mixed} linked={!!(ws.thread ? ws.previous?.feature_id : ws.route.context)}
    close={() => reviewOptions = false}
    apply={choice => { change(() => draft.review = choice ?? null); reviewOptions = false }}/>
{/if}

{#if quick}<QuickStart anchor={quickAnchor} card={quick.card} draft={quick.draft} files={quick.files} {begin} close={leave}/>{/if}

{#if sprint}
  <LaunchForm
    conversation={sprint.feature || ws.role !== 'DEV' ? undefined : ws.thread?.id} featureId={sprint.feature?.id ?? (ws.thread ? ws.previous?.feature_id : ws.route.context)}
    initialScope={sprint.feature ? featureScope(sprint.feature) : draft.prompt} initialLead={sprint.feature ? sprint.pin?.DEV
      : ws.role === 'DEV' && (ws.thread || draft.choseLead || !ws.data!.delivery_defaults?.sprint) ? draft.selection : undefined}
    initialReviewer={sprint.pin?.REV} initialPlanner={sprint.pin?.PLN}
    initialDrive={sprint.drive} close={() => sprint = undefined}
    submitted={() => { draft.review = undefined; draft.helpers = undefined; edit('') }}/>
{/if}

<style>
  .start { flex: 1; display: flex; min-height: 0; padding: 12px var(--gutter); overflow-y: auto }
  .intro { margin: auto; text-align: center; padding-bottom: 14px; width: min(100%, 1010px); min-width: 0 }
  .art { width: 180px; margin: 0 auto 6px }
  .intro h2 { font-weight: 580; font-size: clamp(22px, 2vw, 26px) }
  .intro p { color: var(--dim); margin: 10px 0 18px; font-size: 13.5px }
  /* Where the mark has no room, the datum under the heading says the same. */
  .arriving h2 { position: relative }
  .arriving h2::after {
    content: ""; display: none; position: absolute; left: 50%; bottom: -6px; width: 120px; height: 1px; margin-left: -60px;
    background: linear-gradient(90deg, transparent, var(--mark-3) 14%, var(--mark-3) 86%, transparent);
    transform-origin: 0 50%; animation: datum 2s var(--ease-in-out) both;
  }
  @keyframes datum {
    0% { transform: scaleX(0) }
    45%, 70% { transform: none; opacity: 1 }
    100% { transform: none; opacity: 0 }
  }
  @media (prefers-reduced-motion: reduce) { .arriving h2::after { content: none } }
  .preset-note { justify-content: center; gap: 14px; margin: 14px 0 }
  /* Out of sight while someone writes, and nothing moves for it. */
  .away { visibility: hidden }
  .composer { padding: 8px var(--gutter) 14px; overflow-y: auto }
  .notice .link, .live-status { max-width: 100%; overflow-wrap: anywhere; white-space: normal; text-align: left }
  .moved .grow { flex-basis: 100% }
  .reply-note { color: var(--soft); margin: 0 3px 8px }
  .alert, .notice { margin-bottom: 6px }
  .notice { padding: 6px 4px; color: var(--amber); overflow-wrap: anywhere }
  .box { border: 1px solid var(--line); background: var(--panel); border-radius: 14px; padding: 14px 14px 12px 16px; box-shadow: var(--lit), var(--lift-2) }
  .box:focus-within { border-color: var(--blue-edge) }
  .box.live { border-color: var(--blue-edge) }
  /* The whole box takes what is dragged over the window, and the quiet line says so. */
  .box.dropping { border-color: var(--blue); box-shadow: 0 0 0 3px var(--blue-wash), var(--lift-2); background-image: linear-gradient(var(--blue-wash), var(--blue-wash)) }
  textarea { min-height: 52px; max-height: min(250px, 24dvh); padding: 2px 4px; background: transparent; border: 0; resize: none; font-size: 14px; box-shadow: none }
  .controls { gap: 12px; margin-top: 8px }
  .controls :global(.send), .controls :global(.launch) { margin-left: auto }
  .controls :global(.steer), .controls :global(.launch) { min-height: 34px }
  .meta { font-size: 11px; color: var(--faint); padding: 5px 2px 0; gap: 5px }
  .meta.build { justify-content: space-between; flex-wrap: wrap }
  .extras { column-gap: 14px; row-gap: 1px }
  /* In Ask, let the model note wrap beside the single Subagents action. */
  .meta:not(.build) .extras { flex: none }
  .extras .link { max-width: 100%; text-align: left; min-height: 28px; font-size: 12px; white-space: normal }
  .helpers[aria-pressed=true] { border-radius: 6px; background: var(--selection); padding-inline: 8px }
  .shortcut { flex: none; margin-left: auto }
  .mode { font-size: 11.5px }
  /* The mode stays readable while a turn is in flight: only the choice is locked. */
  .controls :global(.segments button:disabled) { opacity: 1 }
  @media (max-height: 760px) {
    .art { display: none }
    .arriving h2::after { display: block }
    .intro { padding: 8px 0 }
  }
  /* The question panel beside the chat takes that room. */
  @media (max-width: 1500px) { :global(.asks) .shortcut { display: none } }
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
    .controls { position: relative; gap: 7px }
    .controls :global(.segments button) { padding: 6px 8px }
    .intro p { max-width: 290px; margin: 8px auto 16px }
    .art { width: 125px }
    .intro:has(.preset-note) .art { display: none }
    .arriving .intro:has(.preset-note) h2::after { display: block }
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
