<script lang="ts">
  import { workspace as ws } from './workspace.svelte'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import Dialog from './Dialog.svelte'
  import LeadFields from './LeadFields.svelte'
  import { choiceIssue } from './leadChoices'
  import type { Role, Run } from './api'
  import { behind, describeLead, models, providers, workloads, type Provider, type Selection, type Workload } from './models.svelte'
  import { Button } from './lib/ui'

  let { role, action = false, selection = $bindable(), sprint = false, build = false, inlineChat = false, previous, editing = $bindable(false) }:
    { role: Role; action?: boolean; selection: Selection; sprint?: boolean; build?: boolean; inlineChat?: boolean; previous?: Run; editing?: boolean } = $props()
  let inline = $derived(sprint || build || inlineChat)
  let provider = $state<Provider>('codex')
  let model = $state('')
  let effort = $state('')
  let current = $derived(models.resolve(role, selection))
  let inherited = $derived(models.resolve(role, { workload: selection.workload, provider }))
  let issue = $derived(choiceIssue(provider, model, effort, inherited))
  let scope = $derived(build ? 'build' : sprint ? 'sprint' : 'chat')
  let override = $derived(!!(selection.previous?.override || selection.provider || selection.model || selection.effort))
  let preset = $derived(models.resolve(role, { workload: selection.workload }))
  let pinned = $derived(!!selection.previous && (preset.label !== current.label ||
    preset.alternate?.provider !== current.alternate?.provider ||
    preset.alternate?.model !== current.alternate?.model ||
    preset.alternate?.effort !== current.alternate?.effort ||
    preset.alternate?.allow_unknown !== current.alternate?.allow_unknown))
  let switching = $derived(previous && (previous.provider !== current.provider || previous.model !== current.expected.model))
  function change(workload: Workload) {
    selection = { workload }
    editing = false
  }
  export function edit() {
    provider = current.provider
    model = provider === 'opencode' ? current.model : selection.model ?? (override || pinned ? selection.previous?.model : '') ?? ''
    effort = provider === 'opencode' ? current.expected.effort ?? '' : selection.effort ?? (override || pinned ? selection.previous?.effort : '') ?? ''
    editing = !editing
  }
  function apply(reset = false) {
    if (reset ? preset.issue : issue || models.issue(provider, model)) return
    selection = reset ? { workload: selection.workload } : {
      workload: selection.workload, provider, model: model.trim() || undefined, effort: effort || undefined,
    }
    editing = false
  }
</script>

<div class={['picker', { inline }]}>
  <div class="row">
    <select aria-label={inline ? role + ' workload' : 'Workload'} title="Choose a preset for this role"
      value={selection.workload} onchange={e => change(e.currentTarget.value as Workload)}>
      {#each Object.entries(workloads) as [key, name]}<option value={key}>{key === 'question' && action ? 'Question preset' : name}</option>{/each}
    </select>
    <button class={['lead',{override: override || pinned}]} type="button" aria-label={inline ? 'Choose ' + role + ' model' : 'Choose lead model'}
      aria-expanded={editing}
      title={current.label + (override ? ' · Override for this ' + scope : pinned ? ' · Keeping the previous lead' : ' · Following preset')} onclick={edit}>
      <span>{current.label}</span>
      {#if current.alternate?.standard}<b title={'Then ' + behind(current.alternate).join(', ')}>+{behind(current.alternate).length}</b>
      {:else if current.alternate}<b title={'Fallback · ' + providers[current.alternate.provider]}>{ws.data?.reserve ?? 90}% → {providers[current.alternate.provider]}</b>{/if}
      {#if override}<b>Override</b>{:else if pinned}<b>Pinned</b>{/if}
      <ChevronDown size={13}/>
    </button>
  </div>
  {#if current.issue && !inline}
    <p class="switch small" role="status">{current.issue}</p>
  {:else if switching && !current.issue && !editing}
    <p class="switch small">{current.alternate ? 'A new lead gets recent chat history.' :
      'Next turn starts fresh with ' + providers[current.provider] + ' and recent chat history.'}</p>
  {/if}
  {#if editing}
    {#if inline}
      <div class="editor">{@render fields()}</div>
    {:else}
      <Dialog title="Choose lead model" close={() => editing = false}>
        {@render fields()}
      </Dialog>
    {/if}
  {/if}
</div>

{#snippet fields()}
  <div class="fields">
    <div class="summary small">
      <div class="row">
        <strong class="grow">{role} · {selection.workload === 'question' && action ? 'Question preset' : workloads[selection.workload]}</strong>
      </div>
      <div class="dim">{models.saved(role, selection.workload) || !ws.data?.role_defaults ? 'Preset' : 'Default'} · {preset.label}</div>
      {#if preset.alternate?.standard}<div class="dim">Then {behind(preset.alternate).join(', ')}</div>
      {:else if preset.alternate}<div class="dim">{ws.data?.reserve ?? 90}% → {describeLead(preset.alternate)}</div>{/if}
      {#if pinned && current.alternate && !current.alternate.standard}<div class="dim">Pinned fallback · {describeLead(current.alternate)}</div>{/if}
    </div>
    <LeadFields {role} search workload={selection.workload} chat={!!previous} bind:provider bind:model bind:effort {inherited}
      source={preset.provider === provider && models.preset(role, selection.workload)?.model ? models.saved(role, selection.workload) ? 'the preset' : 'the default' : 'the host'}/>
    {#if issue}<p class="small warn" role="status">{issue}</p>{/if}
    <p class="small dim">
      Pin this lead{provider !== 'opencode' && (preset.alternate || current.alternate) ? ' without fallback' : ''}.{previous ? ' Switching shares recent chat history.' : ''}
    </p>
    <div class="actions">
      {#if inline}<Button type="button" onclick={() => editing = false}>Cancel edit</Button>{/if}
      <Button type="button" disabled={!!preset.issue} onclick={() => apply(true)}>{models.saved(role, selection.workload) || !ws.data?.role_defaults ? 'Follow preset' : 'Use default'}</Button>
      <Button variant="primary" type="button" disabled={!!issue || !!models.issue(provider, model)} onclick={() => apply()}>Apply to {scope}</Button>
    </div>
  </div>
{/snippet}

<style>
  .picker { min-width: 0 }
  .picker > .row { gap: 5px }
  select { width: auto; max-width: 47%; font-size: 12px; padding: 3px 4px; background: var(--bg); color: var(--soft); border-color: var(--line) }
  .lead { font-size: 12px; min-height: 28px; gap: 4px; color: var(--dim); border-radius: 6px; padding: 3px 4px; flex-wrap: wrap; justify-content: flex-start; text-align: left }
  .lead span, .summary { overflow-wrap: anywhere }
  .lead:hover { background: var(--hover); color: var(--ink) }
  .lead b { white-space: nowrap; color: var(--accent); font-size: 11px }
  .fields { gap: 12px }
  .summary strong { font-size: 13px }
  @media (max-width: 600px) {
    .fields { gap: 9px }
    .picker > .row { flex-wrap: wrap; gap: 2px 6px }
    .lead { min-height: 32px }
    select { max-width: 100%; min-height: 32px }
  }
  .override { color: var(--accent) }
  .switch { margin-top: 5px; color: var(--amber) }
  .editor { padding-top: 12px }
  .inline .row { flex-wrap: wrap }
  .inline .lead { max-width: 100%; color: var(--soft); text-align: left; min-height: 32px }
  .inline select { max-width: 100%; min-height: 32px }
</style>
