<script lang="ts">
  import Layers from '@lucide/svelte/icons/layers'
  import Blocks from '@lucide/svelte/icons/blocks'
  import Zap from '@lucide/svelte/icons/zap'
  import MessageCircleQuestionMark from '@lucide/svelte/icons/message-circle-question-mark'
  import { workspace as ws } from './workspace.svelte'
  import type { Role } from './api'
  import { models, providers, workloads, type Workload } from './models.svelte'

  let { selected, choose, role, implement = false, action = false }: {
    selected: Workload
    choose: (workload: Workload) => void
    role?: Role; implement?: boolean; action?: boolean
  } = $props()
  const icons = { big: Layers, medium: Blocks, quick: Zap, question: MessageCircleQuestionMark }
  const descriptions = {
    big: 'Complex, multi-step work',
    medium: 'A feature or improvement',
    quick: 'A small, focused change',
    question: 'Research or explanation',
  }
  const choices = Object.keys(workloads) as Workload[]
</script>

<div class="choices" role="group" aria-label={implement ? 'Start work' : 'Model presets'}>
  {#each choices as key}
    {const Icon = $derived(icons[key])}
    {const lead = $derived(role && models.resolve(role, { workload: key }))}
    {const build = $derived(implement && key !== 'question' ? ws.data!.delivery_defaults![key] : undefined)}
    {const name = $derived(key === 'question' && action ? 'Question preset' : workloads[key])}
    {const style = $derived(build?.review ? 'Quality' : 'Direct')}
    <button type="button" aria-pressed={key === selected && !build}
      aria-label={build ? 'Build ' + name + ' · ' + style : name} title={lead?.label}
      onclick={() => choose(key)}>
      <span class="row"><Icon size={16}/>{name}</span>
      {#if implement}
        <b>{build ? 'Build · ' + style + (build.live_drive ? ' · Live drive' : '') : 'Ask · No file edits'}</b>
      {/if}
      <small class="truncate">
        {#if lead}
          {lead.expected.model ? providers[lead.provider] + ' · ' : ''}{lead.model}{lead.effort === 'default' ? '' : ' · ' + lead.effort}
        {:else}
          {descriptions[key]}
        {/if}
      </small>
    </button>
  {/each}
</div>

<style>
  .choices { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: var(--tool-gap); text-align: left; min-width: 0 }
  button { padding: 14px; background: var(--panel); border: 1px solid var(--edge); border-radius: 10px; text-align: left; flex-direction: column; align-items: stretch }
  button:hover { background: var(--raised); border-color: var(--faint) }
  button[aria-pressed=true] { border-color: var(--accent); color: var(--accent); background: var(--selection) }
  span { font-size: 13px; font-weight: 580 }
  b { font-size: 12px; color: var(--accent) }
  small { font-size: 11.5px; color: var(--dim) }
  @media (max-width: 1100px) { .choices { grid-template-columns: repeat(2, minmax(0, 1fr)) } }
  @media (max-width: 600px) {
    button { padding: 10px 8px; gap: 4px }
    b { font-size: 11px }
    span { font-size: 12px; gap: 5px }
    small { display: none }
  }
</style>
