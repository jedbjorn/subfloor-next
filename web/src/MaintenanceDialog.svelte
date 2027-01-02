<script lang="ts">
  import { untrack } from 'svelte'
  import DevSetup from './DevSetup.svelte'
  import { devSetup } from './devSetup.svelte'
  import LeadFields from './LeadFields.svelte'
  import CheckSequence from './CheckSequence.svelte'
  import { modes as ciModes } from './github'
  import Fallbacks from './Fallbacks.svelte'
  import { asFallback, asLead, chosen, type ChosenLead } from './leadChoices'
  import { behind, describeLead, models, type Lead as ModelLead, type Provider } from './models.svelte'
  import { chosenOver } from './lastSave'
  import { active, github, modes, preparing, sourceLabel, type Action, type Dashboard, type Edit, type Lead, type Mode } from './maintenance'
  import { Button, Checkbox, Dialog, Field, Picker } from './lib/ui'

  let { choice, dashboard, current, save, close, disabled }: {
    choice: Edit; dashboard: Dashboard; current: Dashboard; save: (action: Action) => void; close: () => void; disabled: boolean
  } = $props()
  // Keep the exact project and lead the owner opened. Another window can
  // change the dashboard while this dialog is on screen. The last lead and
  // the last mode win; what starts work, and taking over from another admin,
  // needs the records as they were looked at.
  const { lead, revision } = untrack(() => dashboard)
  const project = untrack(() => 'project' in choice ? choice.project : undefined)
  const item = untrack(() => choice.kind === 'work' ? choice.item : undefined)
  const pr = item?.source === 'pr'
  const covered = item?.covered_by ?? []
  const resumed = untrack(() => devSetup.paused?.maintenance)
  if (resumed) devSetup.origin = undefined
  let mode = $state<Mode>(resumed?.mode ?? project?.mode ?? 'off')
  let provider = $state<Provider>(lead?.provider ?? 'codex')
  let model = $state(lead?.model ?? '')
  let effort = $state(lead?.effort ?? '')
  let fallbacks = $state<ChosenLead[]>(lead?.fallback ? [lead.fallback, ...lead.fallback.more ?? []].map(chosen) : [])
  let unknown = $state(lead?.fallback?.allow_unknown ?? true)
  let checked = $state(false)
  let title = $derived(choice.kind === 'lead' ? 'Your maintenance lead' : choice.kind === 'mode'
    ? 'Project maintenance' : !item ? 'Pick up one fix' : pr ? 'Verify PR' : item.state === 'blocked' ? 'Retry fix' : 'Prepare fix')
  let valid = $derived([{ provider, model, effort }, ...fallbacks].every(l =>
    l.model && (l.effort || l.provider === 'opencode') && !models.issue(l.provider, l.model)))
  let next = $derived({ ...asLead({ provider, model, effort }), fallback: asFallback(fallbacks, unknown) })
  let latest = $derived(current.projects.find(p => p.id === project?.id))
  let stale = $derived.by(() => {
    if (!project || (choice.kind === 'mode' && !latest?.run_by)) return false
    if (current.revision !== revision || latest?.revision !== project.revision || latest.github_revision !== project.github_revision ||
        latest.environment_revision !== project.environment_revision || latest.paused !== project.paused) return true
    if (choice.kind !== 'work') return false
    if (latest.items.some(active) || current.projects.flatMap(p => p.items).filter(active).length >= 3) return true
    if (!item) return false
    const selected = latest.items.find(i => i.id === item.id)
    return pr ? !latest.pr_local || !selected?.can_verify || selected.head !== item.head || selected.base !== item.base
      : !selected?.can_prepare
  })
  let canFix = $derived(!!lead && !!project?.verify.trim())
  let canDrive = $derived(canFix && !!project?.live_drive.trim())
  const kept = JSON.stringify(lead && { ...asLead(chosen(lead)), fallback: lead.fallback
    ? asFallback([lead.fallback, ...lead.fallback.more ?? []].map(chosen), lead.fallback.allow_unknown) : null })
  let changed = $derived(JSON.stringify(next) !== kept)
  let invalid = $derived(disabled || stale || (choice.kind === 'lead' ? !changed || !valid
    : choice.kind === 'mode' ? mode === project?.mode || (preparing(mode) && !canFix) || (mode === 'drive' && !canDrive)
    : !!covered.length && !checked))
  let affected = $derived(current.projects.filter(p => !p.run_by && preparing(p.mode)))
  let warning = $derived.by(() => {
    if (choice.kind === 'work' || (choice.kind === 'mode' && mode === project?.mode)) return ''
    const shared = choice.kind === 'lead'
    const pending = shared ? !!lead : preparing(choice.project.mode)
    const events = shared ? current.projects.some(p => p.events && p.events.action !== 'off')
      : latest?.events && latest.events.action !== 'off'
    const resets = [!shared && latest?.notify?.enabled && 'ntfy alerts', events && 'GitHub events'].filter(Boolean).join(' and ')
    const changes = [pending && 'invalidates pending fixes', resets && 'turns off ' + resets].filter(Boolean).join(' and ')
    return changes ? 'Saving ' + changes + (shared ? ' across your projects.' : '.') : ''
  })

  function submit() {
    if (invalid) return
    if (choice.kind === 'lead') {
      // The lead and what stands behind it are two choices: one of them leaves the other as it is now.
      const opened = JSON.parse(kept) as Lead | null, live = current.lead
      const { fallback, ...first } = next
      save({ lead: !opened || !live ? next : {
        ...asLead(chosen(chosenOver<ModelLead>(asLead(chosen(opened)), first, live))),
        fallback: chosenOver(opened.fallback, fallback, live.fallback) } })
    }
    else if (choice.kind === 'mode') save({ operation: 'set', mode })
    else if (item) save({ operation: pr ? 'verify_pr' : 'prepare', item: item.id })
    else save({ operation: 'pickup' })
  }
</script>

<Dialog {title} {close}>
  <div class="fields">
    {#if project && !stale}
      <div>
        <h3>{project.name}</h3>
        <p class="dim">{project.repository}</p>
      </div>
    {/if}
    {#if stale}
      <p class="warn" role="alert">Settings or items changed. Close this dialog and review the latest records.</p>
    {:else if choice.kind === 'lead'}
      {#if !warning}<p>DEV handles fixes across projects.</p>{/if}
      {#if affected.length}
        <p>Uses this lead for {affected.map(p => p.name + ' · ' + modes[p.mode]).join(', ')}.</p>
      {/if}
      <LeadFields bind:provider bind:model bind:effort/>
      <Fallbacks bind:leads={fallbacks} bind:unknown first={provider}/>
    {:else if choice.kind === 'mode' && project}
      <Field label="Maintenance mode">
        <Picker bind:value={mode}>
          {#each Object.entries(modes) as [key, name]}
            <option value={key} disabled={(key === 'prepare' && !canFix) || (key === 'drive' && !canDrive)}>{name}</option>
          {/each}
        </Picker>
      </Field>
      <p>
        {#if mode === 'off'}Stop syncing and hide items.
        {:else if mode === 'track'}Reads GitHub. No model calls.
        {:else}Saving starts no work.{/if}
      </p>
      {#if !canDrive}
        <div class="dim">
          {#if !lead}<p>Choose Set lead to enable fixes.</p>{/if}
          {#if !project.verify.trim() || !project.live_drive.trim()}
            <DevSetup project={project.id} pause={() => ({ maintenance: { project: project.id, mode } })}/>
          {/if}
        </div>
      {/if}
    {:else if choice.kind === 'work' && project}
      {#if item}
        <div class="facts">
          <a href={github(project, item)} target="_blank" rel="noopener noreferrer">{sourceLabel(project, item)}</a>
          {#if pr}
            <p>Head <code>{item.head?.slice(0, 10)}</code> · Base <code>{item.base?.slice(0, 10)}</code></p>
            <p>CI · {ciModes[project.ci]}</p>
          {:else}
            <p>First patched in <code>{item.version}</code> · {item.manifest}</p>
            <p class="dim">{item.advisory} · {item.severity}</p>
          {/if}
        </div>
        {#if covered.length}
          <p>{covered.map(n => 'PR #' + n).join(', ')} may already update this package.</p>
          <Checkbox bind:checked={checked}>Prepare a separate fix anyway</Checkbox>
        {/if}
      {:else}
        <h3>New alerts · highest severity first</h3>
      {/if}
      {#if pr}
        <p>Allow one paid Build for this update. You merge and release.</p>
      {:else}
        <p>Allow one paid, reviewed Build on committed HEAD. You merge and release.</p>
      {/if}
    {/if}
    {#if !stale && warning}<p class="warn">{warning}</p>{/if}
    {#if !stale && project && preparing(mode) && lead}
      <div class="facts">
        <p>DEV · {describeLead(lead)}{lead.fallback ? ' · Then ' + behind(lead.fallback).join(' → ') : ' · Stops at the usage reserve'}</p>
        <p>REV · Your Medium feature preset · Up to one repair</p>
        <p>Saved check · {project.dev} · <code>{project.verify}</code></p>
        <CheckSequence labels={project.check_labels}/>
        {#if mode === 'drive'}<p>Live drive · {project.live_drive}</p>{/if}
      </div>
    {/if}
    <div class="actions">
      <Button onclick={close}>Cancel</Button>
      <Button variant="primary" disabled={!!invalid} onclick={submit}>
        {choice.kind === 'lead' ? 'Save lead' : choice.kind === 'mode' ? 'Save mode' : item ? 'Queue reviewed Build' : 'Sync and pick up one'}
      </Button>
    </div>
  </div>
</Dialog>

<style>
  .fields { font-size: 13px; color: var(--soft); gap: 14px }
  .facts { background: var(--canvas); border-radius: 8px; padding: 12px; line-height: 1.75 }
  h3 { color: var(--ink) }
</style>
