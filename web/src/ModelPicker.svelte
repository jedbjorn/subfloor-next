<script lang="ts">
  import { untrack } from 'svelte'
  import ChevronDown from '@lucide/svelte/icons/chevron-down'
  import Dialog from './Dialog.svelte'
  import LeadFields from './LeadFields.svelte'
  import PresetChoices from './PresetChoices.svelte'
  import { choiceIssue } from './leadChoices'
  import type { Role, Run } from './api'
  import { nextLead } from './nextLead.svelte'
  import { modelName, whyPassed } from './nextModel'
  import { behind, configured, describeLead, initialSelection, models, providers, sameLead, workloads, type Lead, type Provider, type Selection, type Workload } from './models.svelte'
  import { Button } from './lib/ui'

  // One button names what is chosen. It opens the four presets, one click each, and below them a specific model.
  let { role, selection = $bindable(), sprint = false, build = false, inlineChat = false, previous, editing = $bindable(false), picked }:
    { role: Role; selection: Selection; sprint?: boolean; build?: boolean; inlineChat?: boolean; previous?: Run; editing?: boolean; picked?: () => void } = $props()
  let inline = $derived(sprint || build || inlineChat)
  let title = $derived(inline ? 'Choose ' + role + ' model' : 'Choose lead model')
  let provider = $state<Provider>('codex')
  let model = $state('')
  let effort = $state('')
  let current = $derived(models.resolve(role, selection))
  let inherited = $derived(models.resolve(role, { workload: selection.workload, provider }))
  let issue = $derived(choiceIssue(provider, model, effort, inherited))
  let specific = $derived(configured(selection))
  // What runs, as the host says. The preset's first choice can be at its limit or signed out.
  let reopening = $derived(previous?.limited?.choice === 'close' && selection.previous?.id === previous.id && !selection.back_to_first)
  const answer = nextLead(() => current.expected.provider !== 'opencode' && current.issue ? undefined
    : { primary: current.expected, fallback: current.alternate })
  let next = $derived(reopening && answer.value?.passed[0]?.why === 'full'
    ? { lead: current.expected, passed: [], stopped: null } : answer.value)
  let runs = $derived(next?.lead ?? current.expected)
  const short = (lead: Lead) => modelName(lead) + (lead.effort ? ' ' + lead.effort : '')
  let line = $derived(!next ? current.issue ? current.label : '' : next.lead ? short(next.lead) : 'No model can run now')
  const named = (text: string) => specific ? text : workloads[selection.workload] + ' · ' + text
  let detail = $derived([
    next && !next.lead ? line : next ? describeLead(runs) : current.label,
    ...next?.passed.map(p => whyPassed(p)) ?? [],
    next && !next.passed.length && current.alternate && 'Then ' + behind(current.alternate).join(', '),
  ].filter(Boolean).join(' · '))
  // Nothing can take over, so the reason is the message. A missing OpenCode model is said at its field.
  let problem = $derived(next?.stopped || (current.expected.provider !== 'opencode' && current.issue) ||
    (!current.issue && !current.alternate && next?.passed[0] && whyPassed(next.passed[0])))
  let note = $derived(!inline && current.issue || problem)
  let switching = $derived(previous && next && (previous.provider !== runs.provider || previous.model !== runs.model))
  let original = $derived(previous?.lead_policy?.original ?? previous?.lead_policy)
  const first = nextLead(() => previous && !previous.resume_ms && selection.previous?.id === previous.id &&
    original && !sameLead(original.primary, current.expected) ? original : undefined)
  function close() {
    editing = false
    picked?.()
  }
  function choose(choice: Selection) {
    selection = choice
    close()
  }
  // Taking the marked preset changes nothing, so it is not a pick: Ask, Build and quick starts keep choosing theirs.
  function preset(workload: Workload) {
    if (!specific && !selection.previous && workload === selection.workload) return close()
    choose({ workload })
  }
  function use() {
    if (issue || models.issue(provider, model)) return
    choose({ workload: selection.workload, provider, model: model.trim() || undefined, effort: effort || undefined })
  }
  // Each time it opens, from the button or for a new chat, the fields start from what is chosen.
  $effect.pre(() => {
    if (editing) untrack(() => {
      provider = current.provider
      model = provider === 'opencode' ? current.model : selection.model ?? (specific ? selection.previous?.model : '') ?? ''
      effort = provider === 'opencode' ? current.expected.effort ?? '' : selection.effort ?? (specific ? selection.previous?.effort : '') ?? ''
    })
  })
</script>

<div class={['picker', { inline }]}>
  <button class={['lead', { override: specific }]} type="button" aria-label={title} aria-haspopup="dialog"
    title={detail} aria-busy={!line} onclick={() => editing = true}>
    <!-- Until the host has answered, the space stays and no model is named. -->
    <span class={{ waiting: !line }}>{named(line || short(current.expected))}</span>
    <ChevronDown size={13}/>
  </button>
  {#if note}
    <p class="switch small" role="status">{note}</p>
  {:else if first.value?.lead && !first.value.passed.length}
    <button class="link small" onclick={() => choose(initialSelection(role, previous, true))}>Switch back to {short(first.value.lead)}</button>
  {:else if switching && !current.issue}
    <p class="switch small">{current.alternate ? 'A new lead gets recent chat history.' :
      'Next turn starts fresh with ' + providers[runs.provider] + ' and recent chat history.'}</p>
  {/if}
  {#if editing}
    <Dialog {title} close={() => editing = false}>
      <div class="fields choice">
        <PresetChoices focus selected={specific ? undefined : selection.workload} choose={preset}/>
        {#if problem}<p class="small warn" role="status">{problem}</p>{/if}
        <p class="or small dim">or a specific model</p>
        <LeadFields plain bind:provider bind:model bind:effort {inherited}/>
        {#if issue}<p class="small warn" role="status">{issue}</p>{/if}
        <div class="row wrap">
          <span class="grow small dim">For this {build ? 'build' : sprint ? 'sprint' : 'chat'} only.</span>
          <Button type="button" data-focus={specific || undefined} disabled={!!issue || !!models.issue(provider, model)} onclick={use}>Use this model</Button>
        </div>
      </div>
    </Dialog>
  {/if}
</div>

<style>
  .picker { min-width: 0; display: flex; flex-direction: column; align-items: flex-start }
  .lead { max-width: 100%; font-size: 12px; min-height: 28px; gap: 4px; color: var(--dim); border-radius: 6px; padding: 3px 4px; justify-content: flex-start; text-align: left }
  .lead span { min-width: 0; overflow-wrap: anywhere }
  .lead :global(svg) { flex: none }
  .lead:hover { background: var(--hover); color: var(--ink) }
  .waiting { visibility: hidden }
  .override { color: var(--accent) }
  .switch { margin-top: 5px; color: var(--amber) }
  .inline .lead { color: var(--soft); min-height: 32px }
  .inline .override { color: var(--accent) }
  /* The dialog sits inside small print, such as the line under the message box. */
  .choice { gap: 12px; font-size: 13px; color: var(--ink); overflow-wrap: anywhere }
  .or { display: flex; align-items: center; gap: 10px; margin-top: 4px }
  .or::before, .or::after { content: ""; flex: 1; border-top: 1px solid var(--line) }
  @media (max-width: 600px) { .lead { min-height: 32px } }
</style>
