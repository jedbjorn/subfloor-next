<script lang="ts">
  import { Status } from './lib/ui'
  import { combine } from './statusMap'
  import { timestamp } from './api'
  import { platforms, type Match, type ServerMachine } from './environments'

  let { machine, match, now }: { machine: ServerMachine; match: Match; now: number } = $props()
  let checked = $derived(machine.checked_at && Date.parse(machine.checked_at))
  let stale = $derived(!checked || now - checked > 300_000 || checked > now)
  let runner = $derived(!stale && machine.observation?.available && machine.observation.runner)
  // One status for the machine: the most serious fact first, the rest after it.
  let fit = $derived(combine(
    runner && match.recommended ? ['done', 'Recommended at last refresh']
      : machine.paused ? ['warning', 'New work paused']
      : (machine.in_flight || machine.queued || machine.follow_ups) && ['warning', 'Work assigned'],
    stale ? ['warning', 'Check needed']
      : machine.observation?.available === false ? ['offline', 'Machine offline']
      : !runner ? ['warning', machine.runner ? 'Runner unavailable' : 'Runner setup needed']
      : match.missing?.length ? ['warning', 'Missing ' + match.missing.map(id => id === machine.platform ? platforms[machine.platform] + ' tools' : id).join(', ')]
      : !match.missing && ['warning', 'Tools unconfirmed']))
</script>

<div class="fit small">
  <div class="row wrap">
    {#if fit}<strong><Status state={fit.state} label={fit.name} written/></strong>{/if}
    {#if !stale && machine.observation?.available !== false && runner && match.missing && !match.missing.length}
      <span>Runner and required tools confirmed</span>
    {/if}
  </div>
  <span class="dim">{machine.checked_at ? 'Last check ' + timestamp(machine.checked_at, true) : 'No runner check yet'}</span>
</div>

<style>
  .fit { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 4px 12px }
  .row { gap: 4px 12px }
</style>
