<script lang="ts">
  import { timestamp } from './api'
  import { platforms, type Match, type ServerMachine } from './environments'

  let { machine, match, now }: { machine: ServerMachine; match: Match; now: number } = $props()
  let checked = $derived(machine.checked_at && Date.parse(machine.checked_at))
  let stale = $derived(!checked || now - checked > 300_000 || checked > now)
  let runner = $derived(!stale && machine.observation?.available && machine.observation.runner)
</script>

<div class="fit small">
  <div class="row wrap">
    {#if runner && match.recommended}
      <strong class="good">Recommended at last refresh</strong>
    {:else if machine.paused}
      <strong class="warn">New work paused</strong>
    {:else if machine.in_flight || machine.queued || machine.follow_ups}
      <strong class="warn">Work assigned</strong>
    {/if}
    {#if stale}
      <strong class="warn">Check needed</strong>
    {:else if machine.observation?.available === false}
      <strong class="warn">Machine offline</strong>
    {:else if !runner}
      <strong class="warn">{machine.runner ? 'Runner unavailable' : 'Runner setup needed'}</strong>
    {:else if match.missing?.length}
      <strong class="warn">Missing {match.missing.map(id => id === machine.platform ? platforms[machine.platform] + ' tools' : id).join(', ')}</strong>
    {:else if !match.missing}
      <strong class="warn">Tools unconfirmed</strong>
    {:else}
      <span>Runner and required tools confirmed</span>
    {/if}
  </div>
  <span class="dim">{machine.checked_at ? 'Last check ' + timestamp(machine.checked_at, true) : 'No runner check yet'}</span>
</div>

<style>
  .fit { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 4px 12px }
  .row { gap: 4px 12px }
</style>
