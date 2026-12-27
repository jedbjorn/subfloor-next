<script lang="ts">
  import type { Run } from './api'
  import { seatName } from './team'

  type Assignment = NonNullable<Run['assignments']>[number]
  let { steps }: { steps: Assignment[] } = $props()
  const names: Record<string, string> = {
    plan: 'Planning', develop: 'Development', unit: 'Development', check: 'Check',
    review: 'Review', repair: 'Repair', respec: 'Spec correction', verify: 'Verification',
    assess: 'Assessment', sync: 'Sync', conclude: 'Conclusion', liberties: 'Liberty check',
  }
  function stage(step: Assignment) {
    return [step.unit && 'Unit ' + step.unit, names[step.step] ?? step.step,
      step.round && 'round ' + step.round].filter(Boolean).join(' · ')
  }
  let running = $derived(steps.filter(s => s.status === 'running'))
  let latest = $derived(steps.at(-1)!)
</script>

<details class="handoffs">
  <summary>Agent handoffs · {running.length
    ? running.map(s => seatName(s) + ' · ' + stage(s)).join(' / ')
    : seatName(latest) + ' · ' + stage(latest)}</summary>
  <ol>
    {#each steps as step}
      <li><b>{seatName(step)}</b> {stage(step)} <span>{step.status}</span></li>
    {/each}
  </ol>
</details>

<style>
  .handoffs { min-width: 0; font-size: 13px; overflow-wrap: anywhere; color: var(--dim) }
  summary { cursor: pointer; color: var(--blue-text); padding-block: 4px }
  ol { padding-left: 25px; margin: 6px 0 }
  li { padding-block: 3px }
  b { color: var(--ink); font-family: var(--mono); margin-right: 7px }
  span { font-size: 12px; margin-left: 6px }
</style>
