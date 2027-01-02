<script lang="ts">
  // The form that starts a quick fix or a sprint. A mini-sprint has none: a
  // role starts it in the chat.
  // A button opens it empty; a role opens it filled in from the chat
  // (`proposal`, checked by the host in src/launch.rs). Either way the
  // person's Start is the launch, sent as their own request.
  import { untrack } from 'svelte'
  import Play from '@lucide/svelte/icons/play'
  import { active, message } from './api'
  import { workspace as ws, type Assignment } from './workspace.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import DevSetup from './DevSetup.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import RetrySubmission from './RetrySubmission.svelte'
  import { activeDocument, featureScope, type Feature } from './planning'
  import { featureLabel, specLabel } from './references'
  import { directTurnText, turnText } from './delivery'
  import type { LaunchDraft, LaunchValues } from './devSetup.svelte'
  import { needsSetup, unitChoices } from './deliveryDefaults'
  import { openBlockers } from './sprintGo'
  import { models, type Selection } from './models.svelte'
  import { mergeSettings } from './mergeSettings.svelte'
  import MergeQuestion from './MergeQuestion.svelte'
  import { Button, Checkbox, Dialog, Field, Picker, RoleCode, Segmented } from './lib/ui'
  import { carried, formKinds, launchKinds, otherSwitches, proposed, summary, switchFields, type LaunchKind, type LaunchProposal, type LaunchSwitch } from './launchOptions'

  let { close, kind: asked = 'sprint', conversation, initialScope = '', initialCriteria, featureId, initialLead, submitted, fromPlan,
    initialDrive, initialReviewer, initialPlanner, resume, proposal, arrived = false }: {
    close: () => void; kind?: LaunchKind; conversation?: string; submitted?: () => void
    initialScope?: string; initialCriteria?: string; featureId?: string | null; fromPlan?: string
    initialLead?: Selection; initialReviewer?: Selection; initialPlanner?: Selection; initialDrive?: boolean
    resume?: LaunchDraft
    /** The turn that proposed and what the host kept of it. */
    proposal?: { run: string; value: LaunchProposal }
    /** Opened by the reply landing, not by the person. */
    arrived?: boolean
  } = $props()
  // Keep the preview and the submitted revisions together across live refreshes.
  const project = untrack(() => ws.project!)
  const from = untrack(() => resume?.proposal ?? proposal)
  const offer = from?.value
  const role = untrack(() => ws.role)
  const lane = untrack(() => resume ? resume.lane : ws.route.tab === 'Chats' && role === 'DEV' ? ws.lane : undefined)
  const plannerLane = untrack(() => resume ? resume.plannerLane : ws.route.tab === 'Chats' && role === 'PLN' ? ws.lane : undefined)
  // A proposal runs as the next turn of the open DEV chat. Another role's,
  // or one for a feature this chat is not about, gets a DEV chat of its own.
  const target = untrack(() => {
    if (resume || !proposal) return { conversation, feature: featureId ?? null }
    const chat = ws.role === 'DEV' ? ws.thread : undefined
    const linked = chat ? ws.previous?.feature_id ?? null : null
    const named = proposal.value.feature?.id
    return chat && (!named || named === linked) ? { conversation: chat.id, feature: linked } : { conversation: undefined, feature: named ?? null }
  })
  const linked = target.feature
  const key = untrack(() => [ws.data!.user, project.id, ws.data!.delivery_defaults!.grant, 'launch', target.conversation, linked, lane, plannerLane, from?.run ?? fromPlan].join('/'))
  let card = $derived(ws.plan.features.find(f => f.id === linked))
  let detail = $state.raw<Feature & { criteria: string }>()
  let feature = $derived(card && detail?.revision === card.revision ? { ...card, criteria: detail.criteria } : undefined)
  let specs = $derived(ws.plan.docs.filter(d => linked && d.feature_id === linked && d.kind === 'spec' && activeDocument(d)))
  let scope = $derived(feature && {
    title: feature.title, summary: feature.summary, criteria: feature.criteria,
    specs: Object.fromEntries(specs.map(d => [d.id, d.revision]).sort()),
    blockers: Object.fromEntries(ws.plan.features.filter(b => feature?.blockers.includes(b.id) && b.status !== 'shipped')
      .map(b => [b.id, b.title]).sort()),
  })
  const hasCheck = !!project.verify.trim()
  const hasDrive = !!project.live_drive?.trim()
  const previous = untrack(() => target.conversation ? ws.runs.at(-1)?.id : undefined)
  const originalScope = untrack(() => initialScope)
  let defaults = $derived(ws.data!.delivery_defaults!)
  let rounds = $derived(defaults.review_rounds ?? 5)

  // The preset a role saved for work of this size, or the nearest one it has.
  function usual(seat: 'DEV' | 'REV' | 'PLN', kind: LaunchKind): Selection {
    return { workload: kind === 'sprint' ? models.seat(seat, 'big') : launchKinds[kind].preset }
  }
  function proposedScope() {
    return offer?.request || (card ? featureScope(card) : '')
  }
  function initial(): LaunchValues {
    const kind = offer?.kind ?? asked
    const policy = kind === 'sprint' ? defaults.sprint : defaults[launchKinds[kind].preset]
    // What the person named in the chat: a preset or a model.
    const preset = (seat: 'DEV' | 'REV' | 'PLN'): Selection | undefined => {
      const named = offer?.models?.[seat]
      if (named) return { ...usual(seat, kind), provider: named.provider, model: named.model ?? undefined, effort: named.effort ?? undefined }
      return offer?.presets?.[seat] && { workload: offer.presets[seat] }
    }
    const selection = preset('DEV') ?? initialLead ?? usual('DEV', kind)
    const full = !!defaults.sprint || hasCheck
    return {
      kind, scope: offer ? proposedScope() : originalScope,
      criteria: offer?.criteria ?? initialCriteria ?? feature?.criteria ?? '',
      selection, reviewer: preset('REV') ?? initialReviewer ?? usual('REV', kind),
      planner: preset('PLN') ?? initialPlanner ?? usual('PLN', kind),
      chosen: { DEV: !!(preset('DEV') ?? initialLead), REV: !!(preset('REV') ?? initialReviewer), PLN: !!(preset('PLN') ?? initialPlanner) },
      review: full, plan: full,
      drive: proposed(offer, 'live_drive') ?? initialDrive ?? (kind === 'sprint' || policy?.review ? policy?.live_drive ?? false : false),
      repairs: proposed(offer, 'repair') === undefined ? (kind === 'sprint' || policy?.review ? policy?.repairs ?? 1 : 1) : proposed(offer, 'repair') ? 1 : 0,
      maxUnits: (offer?.units ?? defaults.sprint?.max_units ?? 1) as LaunchValues['maxUnits'],
      // Set by the person here, or by the role on their word.
      merge: proposed(offer, 'merge'),
      // A switch a proposal carries starts as the host left it; the rest start off.
      more: Object.fromEntries((Object.keys(launchKinds) as LaunchKind[]).flatMap(k => otherSwitches(k, offer))
        .map(s => [s.key, proposed(offer, s.key) ?? false])),
    }
  }
  let v = $state<LaunchValues>(untrack(() => resume?.values ?? initial()))
  let more = $state(false)
  $effect(() => { mergeSettings.load(project.id, true) })

  let team = $derived(ws.project!.mode !== 'solo')
  // A role's proposal is one kind. The person's own form offers each.
  let choices = $derived(offer ? [v.kind] : formKinds(team))
  let sprint = $derived(v.kind === 'sprint')
  let review = $derived(sprint && v.review)
  let planning = $derived(sprint && v.review && v.plan)
  let others = $derived(otherSwitches(v.kind, offer, review))
  let lead = $derived(models.resolve('DEV', v.selection))
  // Merging is part of a sprint, unless the merge waits for a click here.
  let merges = $derived(review && mergeSettings.github)
  let merge = $derived(!mergeSettings.merge_waits && (v.merge ?? true))
  let units = $derived(planning ? v.maxUnits : 1)
  let goesOn = $derived(planning && !target.conversation ? offer?.continues : undefined)

  function setKind(kind: LaunchKind) {
    v.kind = kind
    if (!v.chosen.DEV) v.selection = usual('DEV', kind)
    if (!v.chosen.REV) v.reviewer = usual('REV', kind)
    if (!v.chosen.PLN) v.planner = usual('PLN', kind)
  }
  function choose(seat: 'DEV' | 'REV' | 'PLN', selection: Selection) {
    v.chosen[seat] = true
    if (seat === 'DEV') v.selection = selection
    else if (seat === 'REV') v.reviewer = selection
    else v.planner = selection
  }
  function setReview(on: boolean) {
    v.review = on
    if (!on) {
      v.plan = v.drive = false
      v.maxUnits = 1
    }
  }
  function setPlan(on: boolean) {
    v.plan = on
    if (on) setReview(true)
    else v.maxUnits = 1
  }
  function setDrive(on: boolean) {
    v.drive = on
    if (on && sprint) setReview(true)
  }

  function settings() {
    const { user, model, effort, presets } = ws.data!
    return {
      settings: JSON.stringify([user, defaults.grant, model, effort, ws.project!.environment_revision,
        target.conversation && ws.runs.at(-1)?.id]),
      scope: JSON.stringify(scope), defaults, presets,
    }
  }
  function policy(d: typeof defaults) {
    const { workload } = v.selection
    return sprint ? d.sprint : workload === 'question' ? null : d[workload]
  }
  // Compare the person's current choices against both sets of presets.
  // Changing a selection here is not itself a change from another window.
  function preview({ settings, defaults, presets }: LaunchDraft['snapshot']) {
    return JSON.stringify([settings, policy(defaults), review && defaults.review_rounds,
      models.request('DEV', v.selection, presets),
      review && models.request('REV', v.reviewer, presets),
      planning && models.request('PLN', v.planner, presets)])
  }
  let pending = $derived(ws.pending[key])
  let snapshot = $state.raw(untrack(() => resume?.snapshot ?? settings()))
  let seeding = untrack(() => !resume)
  let detailError = $state('')
  $effect(() => {
    const id = card?.id
    if (!id) return
    void card?.revision
    const controller = new AbortController()
    ws.getFeature(id, controller.signal).then(result => {
      if (controller.signal.aborted) return
      detail = result
      detailError = ''
      if (seeding) {
        seeding = false
        if (!v.criteria && offer?.criteria === undefined && initialCriteria === undefined) v.criteria = result.criteria
        snapshot = settings()
      }
    }).catch(e => { if (!controller.signal.aborted) detailError = message(e) })
    return () => controller.abort()
  })
  let current = $derived(settings())
  let scopeChanged = $derived(!pending && snapshot.scope !== current.scope)
  let changed = $derived(!pending && (scopeChanged || preview(snapshot) !== preview(current)))
  function pause() {
    return { launch: { values: $state.snapshot(v) as LaunchValues, conversation: target.conversation, featureId: linked,
      fromPlan, snapshot, submitted, proposal: from, lane, plannerLane } }
  }
  let sent = $derived({ prompt: v.scope.trim(), criteria: v.criteria.trim() })
  const same = (request: Assignment) => sent.prompt === request.prompt && sent.criteria === (request.criteria ?? '')
  let busy = $state(false)
  let error = $state('')
  let setup = $derived(review && needsSetup(project, v.drive))
  let issue = $derived.by(() => {
    if (ws.stale) return ws.syncMessage
    if (pending) return
    if (project.id !== ws.project!.id || (sprint && !team)) return 'Reopen this sprint in a Team project.'
    if (project.environment_revision !== ws.project!.environment_revision || project.machine_id !== ws.project!.machine_id)
      return 'The dev target changed. Reopen this form to confirm the check.'
    if (ws.project!.dev_paused) return project.dev + ' is paused for maintenance. New ' + (sprint ? 'sprints' : 'builds') + ' cannot start here until it resumes.'
    if (linked && !card) return 'The linked feature is no longer available.'
    if (linked && !feature) return detailError || 'Loading the saved scope…'
    if (target.conversation && (previous !== ws.runs.at(-1)?.id || active(ws.runs.at(-1)?.status)))
      return 'This chat has a newer turn. Review it before starting.'
    if (scopeChanged) return 'Linked scope changed. Check the current requirements before starting.'
    if (changed) return 'Settings changed. Check the current choices.'
    if (setup) return hasCheck ? 'Live drive needs a saved scenario.' : 'Review needs a saved check.'
    const route = lead.issue ?? (review ? models.resolve('REV', v.reviewer).issue : undefined) ??
      (planning ? models.resolve('PLN', v.planner).issue : undefined)
    if (route) return route
    if (new TextEncoder().encode(sent.prompt + '\n\nAcceptance criteria\n' + sent.criteria).length > 32768) return 'Shorten the scope and acceptance criteria to 32 KiB combined.'
  })
  let disabled = $derived(!v.scope.trim() || busy || !!issue)
  let line = $derived(summary({ kind: v.kind, review, plan: planning, units, drive: review && v.drive, here: !!target.conversation }))
  let granted = $derived(carried(offer, { ...Object.fromEntries(others.map(s => [s.key, !!v.more[s.key]])), merge: merges && merge }))
  let turns = $derived(review ? turnText(v.repairs, planning, units) : directTurnText)
  // Focus goes to Start when a role filled the form in and nothing is missing: read, glance, Enter.
  const ready = untrack(() => !!from && !resume && !disabled)
  // A reply can land mid-keystroke or mid-click. A form that opened by
  // itself starts nothing until it has been on screen long enough to be seen.
  const opened = performance.now()
  const settled = () => !untrack(() => arrived) || performance.now() - opened >= 500

  function dismiss() { if (!busy) close() }
  function finish() {
    if (initialScope === originalScope) submitted?.()
    close()
  }
  $effect(() => {
    const request = pending
    if (!busy && request && ws.receipt(request)) {
      delete ws.pending[key]
      error = ''
      if (same(request)) finish()
    }
  })
  function request(): Assignment {
    const run = launchKinds[v.kind].run
    return {
      launch: ws.launch(policy(defaults), true, previous),
      ...sent, kind: run, role: 'DEV', conversation_id: target.conversation ?? null,
      lane, planner_lane: planning ? plannerLane : undefined,
      selection: models.request('DEV', v.selection), feature_id: linked,
      reviewer: review ? models.request('REV', v.reviewer) : undefined,
      planner: planning ? models.request('PLN', v.planner) : undefined,
      max_units: units > 1 ? units : undefined,
      live_drive: review && v.drive,
      repairs: review ? v.repairs : undefined,
      // Left alone, it follows what the project says about its merges.
      merge_approved: review ? v.merge ?? null : undefined,
      expected_environment_revision: project.environment_revision,
      expected_scope: scope,
      proposal: from?.run,
      // Editing the scope can replace the proposal's target.
      spec: offer?.spec && v.scope.trim() === proposedScope().trim() ? offer.spec : undefined,
      plan_reply: sprint ? fromPlan : undefined,
      continues: goesOn?.id,
      ...switchFields(v.kind, v.more, offer, review),
    }
  }
  async function submit() {
    if (disabled || !settled()) return
    busy = true
    error = ''
    try {
      await ws.send(key, pending ?? request())
      finish()
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

{#snippet other(option: LaunchSwitch)}
  <Checkbox line checked={!!v.more[option.key]} onchange={e => v.more[option.key] = e.currentTarget.checked}>
    {option.label}{#if option.hint} <span class="dim">· {option.hint}</span>{/if}
  </Checkbox>
  {#if option.detail}<span class="dim small hint">{v.more[option.key] ? option.detail.on : option.detail.off}</span>{/if}
{/snippet}

{#snippet seat(name: 'DEV' | 'REV' | 'PLN', selection: Selection)}
  <div class="seat">
    <RoleCode code={name}/>
    <ModelPicker role={name} {sprint} build={!sprint} bind:selection={() => selection, s => choose(name, s)}
      previous={name === 'DEV' && target.conversation ? ws.previous : undefined}/>
  </div>
{/snippet}

<svelte:window onkeydown={e => {
  // Not while the model dialog is open over the form.
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !pending && !(e.target as Element).closest?.('.picker dialog')) { e.preventDefault(); void submit() }
}}/>

<Dialog wide title={launchKinds[v.kind].start} close={dismiss}>
  {#snippet actions()}
    {#if from}<span class="from small dim">Filled in by <RoleCode code={role}/></span>{/if}
  {/snippet}
  <form id="launch-form" class="fields" inert={busy} onsubmit={e => { e.preventDefault(); if (!pending) void submit() }}>
    <div class="head">
      {#if choices.length > 1 && !pending}
        <Segmented fill label="Kind of work" value={v.kind} onchange={setKind}
          options={choices.map(value => ({ value, label: launchKinds[value].label }))}/>
      {/if}
      <p class="summary" id="launch-summary">{line}</p>
      {#each granted as label (label)}
        <p class="granted small">{label} is on: {role} set it on your word.</p>
      {/each}
      {#if goesOn}
        <p class="small">{#if goesOn.stops}Stops Sprint #{goesOn.number} and keeps{:else}Goes on from Sprint #{goesOn.number}. Keeps{/if} its finished {goesOn.units.length === 1 ? 'unit' : 'units'}: {goesOn.units.join(', ')}.</p>
      {/if}
      {#if offer?.notes?.length && !pending}
        <ul class="notes small" aria-label="Changed by the host">
          {#each offer.notes as note}<li>{note}</li>{/each}
        </ul>
      {/if}
    </div>

    {#if fromPlan}<p class="dim small">Only this edited scope goes to the new DEV chat.</p>{/if}
    {#if feature && !pending}
      <details class="linked small">
        <summary>Linked scope · {featureLabel(feature)} · {specs.length} {specs.length === 1 ? 'spec' : 'specs'}</summary>
        <p>{feature.summary}</p>
        {#if feature.criteria}<p>Saved criteria · {feature.criteria}</p>{/if}
        {#each specs as spec}<p>{specLabel(spec)}</p>{/each}
      </details>
      {#if review && specs.length > 8}<p class="dim small">Large scope. The planner can suggest the best way to run it.</p>{/if}
    {/if}
    {#if feature && !pending}
      {#each openBlockers(feature, ws.plan) as note}<p class="warn small">{note}</p>{/each}
    {/if}
    <Field dense label="Scope">
      <textarea data-focus={ready ? undefined : ''} required rows="3" placeholder="What should change?" bind:value={v.scope}></textarea>
    </Field>
    {#if sprint || v.criteria}
      <Field dense label="Acceptance criteria">
        <textarea rows="2" placeholder={planning ? 'How will you know it works? Left empty, PLN writes them.' : 'Optional. How will you know it works?'}
          bind:value={v.criteria}></textarea>
      </Field>
    {/if}

    <section class="seats" aria-label="Who runs it">
      {#if planning}{@render seat('PLN', v.planner)}{/if}
      {@render seat('DEV', v.selection)}
      {#if review}{@render seat('REV', v.reviewer)}{/if}
    </section>

    {#if sprint || others.some(s => !s.more)}
    <section class="options">
      {#if planning}
        <label class="row units">DEV work units
          <Picker size="sm" label="DEV work units" value={String(v.maxUnits)}
            onchange={e => { v.maxUnits = Number(e.currentTarget.value) as LaunchValues['maxUnits'] }}>
            <option value="1">Single unit</option>
            {#each unitChoices as count}<option value={String(count)}>Up to {count} units</option>{/each}
          </Picker>
        </label>
      {/if}
      {#if sprint}
        <Checkbox line checked={v.drive} disabled={!v.drive && (!hasCheck || !hasDrive)}
          title={!hasCheck || !hasDrive ? 'Set up dev environment for Live drive' : undefined}
          onchange={e => setDrive(e.currentTarget.checked)}>Live drive{#if !hasCheck || !hasDrive} <span class="dim">· not set up</span>{/if}</Checkbox>
      {/if}
      {#if merges && mergeSettings.merge_waits}
        <span class="dim small hint">The finished PR waits for you to merge it.</span>
      {:else if merges}
        <Checkbox line checked={merge} onchange={e => v.merge = e.currentTarget.checked}>Merge when verified <span class="dim">· {merge ? 'one PR, merged when its checks pass' : 'the PR waits for you'}</span></Checkbox>
        <MergeQuestion/>
      {/if}
      {#each others.filter(s => !s.more) as option (option.key)}{@render other(option)}{/each}
      {#if setup}<DevSetup drive={hasCheck} {pause}/>{/if}
    </section>
    {/if}

    <details class="more" bind:open={more}>
      <summary>More options</summary>
      <div class="options">
        {#if sprint}
          <Checkbox line checked={planning} disabled={!hasCheck && !planning}
            onchange={e => setPlan(e.currentTarget.checked)}>Plan and conclude with PLN</Checkbox>
          <Checkbox line checked={v.review} disabled={!hasCheck && !v.review}
            onchange={e => setReview(e.currentTarget.checked)}>Independent review with REV</Checkbox>
        {/if}
        {#if review}
          <Checkbox line checked={!!v.repairs} onchange={e => v.repairs = e.currentTarget.checked ? 1 : 0}>Automatic repair</Checkbox>
          <span class="dim small hint">{!v.repairs ? 'Stops at the first request for changes.'
            : `Repairs until REV approves. Asks you after ${rounds} rounds, then every 3.`}</span>
        {/if}
        {#each others.filter(s => s.more) as option (option.key)}{@render other(option)}{/each}
        <div class="check">
          <h3>Saved check · {project.dev}</h3>
          {#if hasCheck}
            <code>{project.verify}</code>
            <CheckSequence labels={project.check_labels}/>
          {:else}
            <p class="warn small">Review requires a saved check.</p>
          {/if}
          {#if hasDrive}
            <details><summary>Saved scenario · Proof goes after 72h; a feature’s, 7 days after it is done</summary><code>{project.live_drive}</code></details>
          {/if}
          {#if !setup && (!hasDrive || !hasCheck)}<DevSetup {pause}/>{/if}
        </div>
      </div>
    </details>

    {#if pending && !busy}
      <RetrySubmission request={pending} {disabled} changed={!same(pending)}
        original={[pending.prompt, pending.criteria].filter(Boolean).join('\n\n')}
        retry={submit} discard={() => { delete ws.pending[key]; error = '' }}/>
    {:else if error && error !== issue}<p class="alert" role="alert">{error}</p>{/if}
    {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
    {#if changed && project.environment_revision === ws.project!.environment_revision && (!linked || feature)}
      <button type="button" class="link" onclick={() => { snapshot = current; error = '' }}>{scopeChanged ? 'Use current scope' : 'Use current settings'}</button>
    {/if}
  </form>
  {#snippet footer()}
    <div class="foot">
      <p class="limits small dim"><strong>{turns}</strong></p>
      <div class="actions">
        <Button type="button" disabled={busy} onclick={dismiss}>Cancel</Button>
        <Button type="submit" form="launch-form" variant="primary" data-focus={ready ? '' : undefined} aria-describedby="launch-summary"
          disabled={disabled || !!pending}><Play size={14}/> {busy ? 'Starting…' : launchKinds[v.kind].start}</Button>
      </div>
    </div>
  {/snippet}
</Dialog>

<style>
  .fields { gap: 16px }
  .head { display: grid; grid-template-columns: minmax(0,1fr); gap: 10px }
  .summary { font-size: 14px; color: var(--ink); line-height: 1.45 }
  .granted { color: var(--ink); border-left: 2px solid var(--blue); padding-left: 10px }
  .notes { list-style: none; padding: 0; margin: 0; display: grid; gap: 2px; color: var(--amber) }
  .from { display: inline-flex; align-items: center; gap: 6px; flex: none; margin-right: 4px }
  textarea { min-height: 4.5em }
  section, .options { display: grid; grid-template-columns: minmax(0,1fr); gap: 6px }
  .seats { gap: 2px; border-block: 1px solid var(--line); padding-block: 8px }
  .seat { display: grid; grid-template-columns: 38px minmax(0,1fr); align-items: start; gap: 8px }
  .seat :global(.code) { padding-top: 9px; font-size: 12px }
  .units { min-height: 30px }
  .units { justify-content: space-between; flex-wrap: wrap }
  .units > :global(.picker) { width: auto }
  summary { cursor: pointer; color: var(--blue-text); font-size: 12.5px; font-weight: 500 }
  .more[open] > summary { margin-bottom: 8px }
  .linked p { margin-top: 6px; white-space: pre-wrap }
  .hint { display: block; margin: -4px 0 2px 24px }
  .check { display: grid; grid-template-columns: minmax(0,1fr); gap: 5px; border-top: 1px solid var(--line); padding-top: 10px; margin-top: 4px }
  h3 { font-size: 13px }
  code { display: block; font-size: 12px; color: var(--soft); white-space: pre-wrap; max-height: 9em; overflow-y: auto }
  .foot { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 10px 16px; padding: 12px 22px; border-top: 1px solid var(--line) }
  .limits strong { color: var(--soft); font-weight: 550 }
  .foot .actions { margin-left: auto }
  @media (max-width: 600px) {
    .fields { gap: 12px }
    .units { min-height: 36px }
    .foot { padding: 10px 16px max(10px, env(safe-area-inset-bottom)) }
    .seat { grid-template-columns: 34px minmax(0,1fr) }
  }
  @media (max-width: 470px) { textarea { font-size: 16px } }
</style>
