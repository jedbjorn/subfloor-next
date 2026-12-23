<script lang="ts">
  // The one form that starts work: a quick fix, a mini-sprint or a sprint.
  // A button opens it empty; a role opens it filled in from the chat
  // (`proposal`, checked by the host in src/launch.rs). Either way the
  // person's Start is the launch, sent as their own request.
  import { untrack } from 'svelte'
  import Play from '@lucide/svelte/icons/play'
  import Dialog from './Dialog.svelte'
  import { active, message, type Role } from './api'
  import { workspace as ws, type Assignment } from './workspace.svelte'
  import ModelPicker from './ModelPicker.svelte'
  import DevSetup from './DevSetup.svelte'
  import JobWake from './JobWake.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import RetrySubmission from './RetrySubmission.svelte'
  import { activeDocument, featureScope } from './planning'
  import { featureLabel, specLabel } from './references'
  import { stepLimit, timeLimit, turnText } from './delivery'
  import type { LaunchDraft, LaunchValues } from './devSetup.svelte'
  import { needsSetup, repairLimit, unitChoices } from './deliveryDefaults'
  import { models, type Selection } from './models.svelte'
  import { mergeSettings } from './mergeSettings.svelte'
  import { Button, Checkbox, Field, RoleCode, Segmented } from './lib/ui'
  import { allKinds, carried, kindsFor, launchKinds, otherSwitches, proposed, summary, switchFields, type LaunchKind, type LaunchProposal, type LaunchSwitch } from './launchOptions'

  let { close, kind: asked = 'sprint', conversation, initialScope = '', initialCriteria, featureId, initialLead, submitted, fromPlan = false,
    initialDrive, initialReviewer, initialPlanner, resume, proposal, opener, arrived = false }: {
    close: () => void; kind?: LaunchKind; conversation?: string; submitted?: () => void
    initialScope?: string; initialCriteria?: string; featureId?: string | null; fromPlan?: boolean
    initialLead?: Selection; initialReviewer?: Selection; initialPlanner?: Selection; initialDrive?: boolean
    resume?: LaunchDraft
    /** The turn that proposed and what the host kept of it. */
    proposal?: { run: string; value: LaunchProposal }
    /** The role whose chat it opens from: it starts what that role can. */
    opener?: Role
    /** Opened by the reply landing, not by the person. */
    arrived?: boolean
  } = $props()
  // Keep the preview and the submitted revisions together across live refreshes.
  const project = untrack(() => ws.project!)
  const from = untrack(() => resume?.proposal ?? proposal)
  const offer = from?.value
  const role = untrack(() => ws.role)
  const chat = untrack(() => resume ? resume.opener : proposal ? ws.role : opener)
  // A proposal runs as the next turn of the open DEV chat. Another role's,
  // or one for a feature this chat is not about, gets a DEV chat of its own.
  const target = untrack(() => {
    if (resume || !proposal) return { conversation, feature: featureId ?? null }
    const chat = ws.role === 'DEV' ? ws.thread : undefined
    const linked = chat ? ws.runs.at(-1)?.feature_id ?? null : null
    const named = proposal.value.feature?.id
    return chat && (!named || named === linked) ? { conversation: chat.id, feature: linked } : { conversation: undefined, feature: named ?? null }
  })
  const linked = target.feature
  const key = untrack(() => [ws.data!.user, project.id, ws.data!.delivery_defaults!.grant, 'launch', target.conversation, linked].join('/'))
  const feature = ws.plan.features.find(f => f.id === linked)
  const specs = ws.plan.docs.filter(d => linked && d.feature_id === linked && d.kind === 'spec' && activeDocument(d))
  const hasCheck = !!project.verify.trim()
  const hasDrive = !!project.live_drive?.trim()
  const previous = untrack(() => target.conversation ? ws.runs.at(-1)?.id : undefined)
  const originalScope = untrack(() => initialScope)
  const defaults = untrack(() => ws.data!.delivery_defaults!)
  const rounds = defaults.review_rounds ?? 5

  // A mini-sprint's PLN only sums up what was agreed and built.
  const closing = { 'quick-fix': 'quick', 'mini-sprint': 'quick', sprint: 'big' } as const
  function initial(): LaunchValues {
    const kind = offer?.kind ?? asked
    const policy = kind === 'sprint' ? defaults.sprint : defaults[launchKinds[kind].preset]
    const preset = (seat: 'DEV' | 'REV' | 'PLN') => offer?.presets?.[seat] && { workload: offer.presets[seat] }
    const selection = preset('DEV') ?? initialLead ?? { workload: launchKinds[kind].preset }
    const full = !!defaults.sprint || hasCheck
    return {
      kind, scope: offer ? offer.request || (feature ? featureScope(feature) : '') : originalScope,
      criteria: offer?.criteria ?? initialCriteria ?? feature?.criteria ?? '',
      selection, reviewer: preset('REV') ?? initialReviewer ?? { workload: kind === 'sprint' ? 'big' : selection.workload },
      planner: preset('PLN') ?? initialPlanner ?? { workload: closing[kind] },
      chosen: { DEV: !!(preset('DEV') ?? initialLead), REV: !!(preset('REV') ?? initialReviewer), PLN: !!(preset('PLN') ?? initialPlanner) },
      review: full, plan: full,
      drive: proposed(offer, 'live_drive') ?? initialDrive ?? (kind === 'sprint' || policy?.review ? policy?.live_drive ?? false : false),
      repairs: proposed(offer, 'repair') === undefined ? (kind === 'sprint' || policy?.review ? policy?.repairs ?? 1 : 1) : proposed(offer, 'repair') ? 1 : 0,
      maxUnits: (offer?.units ?? defaults.sprint?.max_units ?? 1) as LaunchValues['maxUnits'],
      wake: proposed(offer, 'wake') ?? false,
      // The person's own form grants merging by default. A role's proposal
      // does only with the person's words.
      merge: offer ? proposed(offer, 'merge') ?? false : true,
      // A switch a proposal carries starts as the host left it; the rest start off.
      more: Object.fromEntries((Object.keys(launchKinds) as LaunchKind[]).flatMap(k => otherSwitches(k, offer))
        .map(s => [s.key, proposed(offer, s.key) ?? false])),
    }
  }
  let v = $state<LaunchValues>(untrack(() => resume?.values ?? initial()))
  let editing = $state({ DEV: false, REV: false, PLN: false })
  let more = $state(false)
  $effect(() => { mergeSettings.load(project.id) })

  let team = $derived(ws.project!.mode !== 'solo')
  // A proposal from before keeps the kind it has.
  let choices = $derived(allKinds(team).filter(kind => !chat || kindsFor(chat, team).includes(kind) || kind === (offer?.kind ?? asked)))
  let sprint = $derived(v.kind === 'sprint')
  let review = $derived(v.kind === 'mini-sprint' || (sprint && v.review))
  let planning = $derived(sprint && v.review && v.plan)
  let pln = $derived(planning || v.kind === 'mini-sprint')
  let others = $derived(otherSwitches(v.kind, offer, review))
  let lead = $derived(models.resolve('DEV', v.selection))
  let canWake = $derived(v.kind !== 'mini-sprint' && lead.provider === 'codex')
  let wake = $derived(!review && canWake && v.wake)
  let singleUnit = $derived(lead.provider === 'opencode')
  let repairs = $derived(repairLimit(v.repairs, v.drive))
  let merge = $derived(sprint && review && mergeSettings.github && v.merge)
  let units = $derived(planning ? v.maxUnits : 1)

  function setKind(kind: LaunchKind) {
    v.kind = kind
    if (!v.chosen.DEV) v.selection = { workload: launchKinds[kind].preset }
    if (!v.chosen.REV) v.reviewer = { workload: kind === 'sprint' ? 'big' : v.selection.workload }
    if (!v.chosen.PLN) v.planner = { workload: closing[kind] }
    editing = { DEV: false, REV: false, PLN: false }
  }
  function choose(seat: 'DEV' | 'REV' | 'PLN', selection: Selection) {
    v.chosen[seat] = true
    if (seat === 'DEV') {
      v.selection = selection
      if (!v.chosen.REV && !sprint) v.reviewer = { workload: selection.workload }
    } else if (seat === 'REV') v.reviewer = selection
    else v.planner = selection
  }
  function setReview(on: boolean) {
    v.review = on
    if (on) v.wake = false
    else {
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
    const { user, timeout_seconds, delivery_defaults, model, effort, presets } = ws.data!
    // Enrollment alone leaves the reviewed models and fallback policy intact.
    const routes = presets.filter(p => p.role !== 'ADM').map(({ follow_latest, ...choice }) => choice)
    return JSON.stringify([user, delivery_defaults, timeout_seconds, model, effort, routes, ws.project!.environment_revision,
      linked && ws.project!.plan_revision, target.conversation && ws.runs.at(-1)?.id])
  }
  let pending = $derived(ws.pending[key])
  let snapshot = $state(untrack(() => resume?.snapshot ?? settings()))
  let changed = $derived(!pending && snapshot !== settings())
  function pause() {
    return { launch: { values: $state.snapshot(v) as LaunchValues, conversation: target.conversation, featureId: linked,
      fromPlan, snapshot, submitted, proposal: from, opener: chat } }
  }
  let prompt = $derived(v.criteria.trim() ? v.scope.trim() + '\n\nAcceptance criteria\n' + v.criteria.trim() : v.scope.trim())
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
    if (linked && (!feature || project.plan_revision !== ws.project!.plan_revision))
      return 'Project planning changed. Reopen this form to check the linked requirements.'
    if (target.conversation && (previous !== ws.runs.at(-1)?.id || active(ws.runs.at(-1)?.status)))
      return 'This chat has a newer turn. Review it before starting.'
    if (changed) return 'Settings changed. Check the current choices.'
    if (setup) return hasCheck ? 'Live drive needs a saved scenario.' : 'Review needs a saved dev check.'
    if (editing.DEV || (review && editing.REV) || (pln && editing.PLN)) return 'Apply or cancel the model edit before starting.'
    const route = lead.issue ?? (review ? models.resolve('REV', v.reviewer).issue : undefined) ??
      (pln ? models.resolve('PLN', v.planner).issue : undefined)
    if (route) return route
    if (singleUnit && units > 1) return 'OpenCode requires a single unit. Choose Single unit or another DEV lead.'
    if (new TextEncoder().encode(prompt).length > 32768) return 'Shorten the scope and acceptance criteria to 32 KiB combined.'
  })
  let disabled = $derived(!v.scope.trim() || (sprint && !v.criteria.trim()) || busy || !!issue)
  let line = $derived(summary({ kind: v.kind, review, plan: planning, units, drive: review && v.drive, here: !!target.conversation }))
  let granted = $derived(carried(offer, { ...Object.fromEntries(others.map(s => [s.key, !!v.more[s.key]])), merge }))
  let turns = $derived(review ? turnText(repairs, planning || (pln && 'concludes'), units) : wake ? 'Up to 2 model turns' : '1 model turn')
  let limit = $derived(review ? stepLimit(ws.data!.timeout_seconds) : timeLimit(ws.data!.timeout_seconds) + ' limit' + (wake ? ' per run' : ''))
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
      if (prompt === request.prompt) finish()
    }
  })
  function request(): Assignment {
    const run = launchKinds[v.kind].run
    const { workload } = v.selection
    const expected = sprint ? defaults.sprint : workload === 'question' ? null : defaults[workload]
    return {
      launch: ws.launch(expected, true, previous),
      prompt, kind: run, role: 'DEV', conversation_id: target.conversation ?? null,
      selection: models.request('DEV', v.selection), feature_id: linked, wake_on_jobs: wake,
      reviewer: review ? models.request('REV', v.reviewer) : undefined,
      planner: pln ? models.request('PLN', v.planner) : undefined,
      max_units: units > 1 ? units : undefined,
      live_drive: review && v.drive,
      repairs: review ? repairs : undefined,
      merge_approved: merge ? true : undefined,
      expected_environment_revision: project.environment_revision,
      expected_plan_revision: linked ? project.plan_revision : undefined,
      proposal: from?.run,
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
  <Checkbox checked={!!v.more[option.key]} onchange={e => v.more[option.key] = e.currentTarget.checked}>
    {option.label}{#if option.hint} <span class="dim">· {option.hint}</span>{/if}
  </Checkbox>
  {#if option.detail}<span class="dim small hint">{v.more[option.key] ? option.detail.on : option.detail.off}</span>{/if}
{/snippet}

{#snippet seat(name: 'DEV' | 'REV' | 'PLN', selection: Selection)}
  <div class="seat">
    <RoleCode code={name}/>
    <ModelPicker role={name} {sprint} build={!sprint} action bind:selection={() => selection, s => choose(name, s)}
      bind:editing={editing[name]} previous={name === 'DEV' && target.conversation ? ws.runs.at(-1) : undefined}/>
  </div>
{/snippet}

<svelte:window onkeydown={e => {
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !pending) { e.preventDefault(); void submit() }
}}/>

<div class="launch">
<Dialog title={launchKinds[v.kind].start} close={dismiss}>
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
      {#each granted as grant (grant.key)}
        <p class="granted small">{grant.label} is on: you said “{grant.said}”.</p>
      {/each}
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
    <Field dense label="Scope">
      <textarea data-focus={ready ? undefined : ''} required rows="3" placeholder="What should change?" bind:value={v.scope}></textarea>
    </Field>
    {#if v.kind !== 'quick-fix' || v.criteria}
      <Field dense label="Acceptance criteria">
        <textarea required={sprint} rows="2" placeholder={sprint ? 'How will you know it works?' : 'Optional. How will you know it works?'}
          bind:value={v.criteria}></textarea>
      </Field>
    {/if}

    <section class="seats" aria-label="Who runs it">
      {#if planning}{@render seat('PLN', v.planner)}{/if}
      {@render seat('DEV', v.selection)}
      {#if review}{@render seat('REV', v.reviewer)}{/if}
      {#if pln && !planning}{@render seat('PLN', v.planner)}{/if}
    </section>

    {#if v.kind !== 'quick-fix' || others.some(s => !s.more)}
    <section class="options">
      {#if planning}
        <label class="row units">DEV work units
          <select aria-label="DEV work units" bind:value={v.maxUnits}>
            <option value={1}>Single unit</option>
            {#each unitChoices as count}<option value={count} disabled={singleUnit}>Up to {count} units</option>{/each}
          </select>
        </label>
      {/if}
      {#if v.kind !== 'quick-fix'}
        <Checkbox checked={v.drive} disabled={(!v.drive && (!hasCheck || !hasDrive)) || wake}
          title={!hasCheck || !hasDrive ? 'Set up dev environment for Live drive' : undefined}
          onchange={e => setDrive(e.currentTarget.checked)}>Live drive{#if !hasCheck || !hasDrive} <span class="dim">· not set up</span>{/if}</Checkbox>
      {/if}
      {#if sprint && review && mergeSettings.github}
        <Checkbox bind:checked={v.merge}>Merge approved units <span class="dim">· each approved PR merges when its checks pass</span></Checkbox>
      {/if}
      {#each others.filter(s => !s.more) as option (option.key)}{@render other(option)}{/each}
      {#if setup}<DevSetup drive={hasCheck} {pause}/>{/if}
    </section>
    {/if}

    <details class="more" bind:open={more}>
      <summary>More options</summary>
      <div class="options">
        {#if sprint}
          <Checkbox checked={planning} disabled={(!hasCheck && !planning) || wake}
            onchange={e => { editing.PLN = false; setPlan(e.currentTarget.checked) }}>Plan and conclude with PLN</Checkbox>
          <Checkbox checked={v.review} disabled={(!hasCheck && !v.review) || wake}
            onchange={e => { editing.REV = false; setReview(e.currentTarget.checked) }}>Independent review with REV</Checkbox>
        {/if}
        {#if review}
          <Checkbox checked={!!repairs} disabled={v.drive} onchange={e => v.repairs = e.currentTarget.checked ? 1 : 0}>Automatic repair</Checkbox>
          <span class="dim small hint">{!repairs ? 'Stops at the first request for changes.'
            : `${v.drive ? 'Live drive always repairs.' : 'Repairs until REV approves.'} Asks you after ${rounds} rounds, then every 3.`}</span>
        {/if}
        {#if canWake}
          <JobWake bind:checked={v.wake} disabled={review}/>
          {#if review}<p class="dim small hint">Job wake requires DEV only.</p>{/if}
        {/if}
        {#each others.filter(s => s.more) as option (option.key)}{@render other(option)}{/each}
        <div class="check">
          <h3>Dev check · {project.dev}</h3>
          {#if hasCheck}
            <code>{project.verify}</code>
            <CheckSequence labels={project.check_labels}/>
          {:else}
            <p class="warn small">Review requires a saved check.</p>
          {/if}
          {#if hasDrive}
            <details><summary>Saved scenario · Proof expires in 24h</summary><code>{project.live_drive}</code></details>
          {/if}
          {#if !setup && (!hasDrive || !hasCheck)}<DevSetup {pause}/>{/if}
        </div>
      </div>
    </details>

    {#if pending && !busy}
      <RetrySubmission request={pending} {disabled} changed={prompt !== pending.prompt}
        retry={submit} discard={() => { delete ws.pending[key]; error = '' }}/>
    {:else if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if issue}<p class="warn small" role="status">{issue}</p>{/if}
    {#if singleUnit && planning && !issue}<p class="dim small">OpenCode supports one DEV work unit per sprint.</p>{/if}
    {#if changed && project.environment_revision === ws.project!.environment_revision && (!linked || project.plan_revision === ws.project!.plan_revision)}
      <button type="button" class="link" onclick={() => snapshot = settings()}>Use current settings</button>
    {/if}
  </form>
  {#snippet footer()}
    <div class="foot">
      <p class="limits small dim"><strong>{turns}</strong> · {limit}</p>
      <div class="actions">
        <Button type="button" disabled={busy} onclick={dismiss}>Cancel</Button>
        <Button type="submit" form="launch-form" variant="primary" data-focus={ready ? '' : undefined} aria-describedby="launch-summary"
          disabled={disabled || !!pending}><Play size={14}/> {busy ? 'Starting…' : launchKinds[v.kind].start}</Button>
      </div>
    </div>
  {/snippet}
</Dialog>
</div>

<style>
  .launch { display: contents }
  .launch :global(dialog) { width: min(620px, 94vw) }
  .fields { gap: 16px; overflow-wrap: anywhere }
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
  .options :global(.checkbox), .units { min-height: 30px; font-size: 13px }
  .units { justify-content: space-between; flex-wrap: wrap }
  .units select { width: auto; font-size: 12px; padding: 5px }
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
    .options :global(.checkbox:not(.job-wake)), .units { min-height: 36px }
    .foot { padding: 10px 16px max(10px, env(safe-area-inset-bottom)) }
    .seat { grid-template-columns: 34px minmax(0,1fr) }
  }
  @media (max-width: 470px) { textarea { font-size: 16px } }
</style>
