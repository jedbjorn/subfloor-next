<script module lang="ts">
  import type { RepairLimit, UnitLimit } from './api'
  import type { Selection } from './models.svelte'
  export interface ReviewChoice {
    review: boolean
    plan: boolean
    drive: boolean
    repairs: RepairLimit
    maxUnits: UnitLimit
    reviewer: Selection
    planner: Selection
    editingRev: boolean
    editingPln: boolean
    /** YOLO: deliver without stopping to ask. */
    yolo: boolean
  }
  export function initialReview(full: boolean): ReviewChoice {
    return {
      review: full, plan: full, drive: false, repairs: 1, maxUnits: 1, editingRev: false, editingPln: false, yolo: false,
      planner: { workload: 'big' }, reviewer: { workload: 'big' },
    }
  }
</script>

<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { Project } from './api'
  import { stepLimit, timeLimit, turnText } from './delivery'
  import { workspace as ws } from './workspace.svelte'
  import DevSetup from './DevSetup.svelte'
  import type { devSetup } from './devSetup.svelte'
  import { repairLimit, unitChoices } from './deliveryDefaults'
  import ModelPicker from './ModelPicker.svelte'
  import JobWake from './JobWake.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import { Checkbox } from './lib/ui'

  let { project, pause, choice = $bindable(), assignment, development, mixed = false, canWake = false, singleUnit = false, wake = $bindable(false) }: {
    pause: () => Parameters<typeof devSetup.open>[1]
    project: Project; choice: ReviewChoice; assignment?: Snippet; development: Snippet
    mixed?: boolean; canWake?: boolean; singleUnit?: boolean; wake?: boolean
  } = $props()
  let sprint = $derived(!!assignment)
  let hasCheck = $derived(!!project.verify.trim())
  let hasDrive = $derived(!!project.live_drive?.trim())
  let planning = $derived(sprint && choice.plan && choice.review)
  let wakeOnly = $derived(canWake && wake)
  let repairs = $derived(repairLimit(choice.repairs, choice.drive))
  let turns = $derived(choice.review ? turnText(repairs, planning, choice.maxUnits) : wakeOnly ? 'Up to 2 model turns' : '1 model turn')
  let rounds = $derived(ws.data?.delivery_defaults?.review_rounds ?? 5)
  function review(enabled: boolean) {
    choice.review = enabled
    if (!enabled) {
      choice.plan = choice.drive = choice.yolo = false
      choice.maxUnits = 1
      choice.editingRev = choice.editingPln = false
    } else wake = false
  }
</script>

<div class={['options', { sprint }]}>
  <div class="column">
    {@render assignment?.()}
    {#if planning}
      <section>
        <label class="row allowance">DEV work units
          <select aria-label="DEV work units" bind:value={choice.maxUnits}>
            <option value={1}>Single unit</option>
            {#each unitChoices as count}
              <option value={count} disabled={singleUnit}>Up to {count} units</option>
            {/each}
          </select>
        </label>
        {#if singleUnit}
          <p class="dim small">OpenCode supports one DEV work unit per sprint.</p>
        {/if}
      </section>
    {/if}
    <section>
      <h3>Dev check · {project.dev}</h3>
      {#if hasCheck}
        <code>{project.verify}</code>
        <CheckSequence labels={project.check_labels}/>
      {:else}
        <p class="warn small">Review requires a saved check.</p>
      {/if}
    </section>
    <section>
      <Checkbox checked={choice.drive} disabled={(!choice.drive && (!hasCheck || !hasDrive)) || wakeOnly}
        title={!hasCheck || !hasDrive ? 'Set up dev environment for Live drive' : undefined}
        onchange={e => { choice.drive = e.currentTarget.checked; if (choice.drive) review(true) }}>Live drive</Checkbox>
      {#if hasDrive}
        <details><summary>Saved scenario · Proof expires in 24h</summary><code>{project.live_drive}</code></details>
      {/if}
      {#if !hasDrive || !hasCheck}<DevSetup {pause}/>{/if}
    </section>
    {#if sprint && canWake}
      <section>
        <JobWake bind:checked={wake} disabled={choice.review}/>
        {#if choice.review}<p class="dim small">Job wake requires DEV only.</p>{/if}
      </section>
    {/if}
  </div>
  <div class="column">
    {#if sprint}
      <h3 class="flow mono">{planning ? 'PLN → DEV → REV → PLN' : choice.review ? 'DEV → REV' : 'DEV only'}</h3>
      <section>
        <Checkbox checked={planning} disabled={(!hasCheck && !planning) || wakeOnly}
          onchange={e => {
            choice.plan = e.currentTarget.checked
            choice.editingPln = false
            if (choice.plan) review(true)
            else choice.maxUnits = 1
          }}>Plan and conclude with PLN</Checkbox>
        {#if planning}
          <ModelPicker role="PLN" bind:selection={choice.planner} sprint bind:editing={choice.editingPln}/>
        {/if}
      </section>
    {/if}
    <section>
      {@render development()}
    </section>
    <section>
      <Checkbox disabled={(!hasCheck && !choice.review) || wakeOnly} checked={choice.review}
        onchange={e => review(e.currentTarget.checked)}>Independent review with REV</Checkbox>
      {#if choice.review}
        <ModelPicker role="REV" bind:selection={choice.reviewer} {sprint} build={!sprint} bind:editing={choice.editingRev}/>
        <Checkbox checked={!!repairs} disabled={choice.drive}
          onchange={e => choice.repairs = e.currentTarget.checked ? 1 : 0}>Automatic repair</Checkbox>
        <span class="dim small">{repairs ? `Repairs until REV approves. Asks you after ${rounds} rounds, then every 3.` : 'Stops at the first request for changes.'}{choice.drive ? ' Live drive always repairs.' : ''}</span>
        <Checkbox bind:checked={choice.yolo}>YOLO</Checkbox>
        <span class="dim small">{choice.yolo
          ? 'Deliver without stopping to ask. Runs with Full access. Keeps going past review check-ins; sign-ins and round 8 still ask. Ends with the liberties taken.'
          : 'Deliver without stopping to ask. Runs with Full access.'}</span>
      {:else if wakeOnly}
        <p class="warn small">Turn off job wake to enable independent review.</p>
      {:else if !sprint}
        <p class="dim small">Live drive includes review.</p>
      {/if}
    </section>
  </div>
</div>
<div class="limits row wrap">
  <strong>{turns}</strong>
  {#if mixed}<strong>Plus up to 5 helper requests across DEV and repairs</strong>{/if}
  {#if ws.data?.timeout_seconds}<span>{choice.review ? stepLimit(ws.data.timeout_seconds) : timeLimit(ws.data.timeout_seconds) + ' limit' + (wakeOnly ? ' per run' : '')}</span>{/if}
  <span>No merge or deployment</span>
</div>

<style>
  .options, .column, section { display: grid; grid-template-columns: minmax(0,1fr); align-content: start; gap: 12px }
  section { gap: 5px }
  h3 { font-size: 13px }
  .flow { color: var(--accent) }
  code { display: block; font-size: 12px; color: var(--soft); white-space: pre-wrap; max-height: 9em; overflow-y: auto }
  summary { cursor: pointer; font-size: 12px; color: var(--accent) }
  label, .options :global(.checkbox) { min-height: 28px }
  .allowance { flex-wrap: wrap; font-size: 12px; margin-block: 4px; justify-content: space-between }
  select { width: auto; font-size: 12px; padding: 5px }
  .limits { color: var(--dim); font-size: 12px; border-top: 1px solid var(--line); padding-top: 12px; gap: 5px 16px }
  strong { color: var(--ink) }
  @media (min-width: 800px) {
    .sprint { grid-template-columns: repeat(2, minmax(0,1fr)); gap: 22px }
    .sprint .column + .column { border-left: 1px solid var(--line); padding-left: 22px }
    .limits span:last-child { margin-left: auto }
  }
  @media (max-width: 600px) {
    label, .options :global(.checkbox:not(.job-wake)) { min-height: 36px }
    .sprint .column + .column { border-top: 1px solid var(--line); padding-top: 12px }
  }
</style>
