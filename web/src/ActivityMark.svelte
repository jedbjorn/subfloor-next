<script lang="ts">
  import CirclePause from '@lucide/svelte/icons/circle-pause'
  import CircleQuestionMark from '@lucide/svelte/icons/circle-question-mark'
  import CircleX from '@lucide/svelte/icons/circle-x'
  import PackageCheck from '@lucide/svelte/icons/package-check'
  import { Status, cuts, shapes } from './lib/ui'
  import type { State } from './activitySignals'
  import type { AgentMark } from './team'

  // `hint`: the words show as a tooltip. An agent's card says them itself, after its own delay.
  let { state, label, dense = false, hint = true }: { state: State | AgentMark; label: string; dense?: boolean; hint?: boolean } = $props()
  const icons = { result: PackageCheck, paused: CirclePause, question: CircleQuestionMark, failed: CircleX }
  let size = $derived(dense ? 15 : 17)
</script>

{#if state === 'blocked'}
  <!-- The blocked sign of the status language, as a line drawing beside the other marks. -->
  <span class="mark" data-status={state} role="img" aria-label={label} title={hint ? label : undefined}>
    <svg class="lucide" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
      stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={shapes.stop}/>{@html cuts.stop}</svg>
  </span>
{:else if state === 'result' || state === 'paused' || state === 'question' || state === 'failed'}
  {const Icon = $derived(icons[state])}
  <span class="mark" data-status={state} role="img" aria-label={label} title={hint ? label : undefined}><Icon {size}/></span>
{:else}
  <Status state={state === 'needs' ? 'you' : state === 'queued' ? 'waiting' : 'working'}
    {label} size={dense ? 'dense' : 'row'} embedded/>
{/if}

<style>
  .mark { display: inline-flex; flex: none; margin-left: auto; color: var(--ok) }
  [data-status=paused], [data-status=question] { color: var(--purple-text) }
  [data-status=blocked], [data-status=failed] { color: var(--danger) }
</style>
