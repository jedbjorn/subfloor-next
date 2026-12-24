<script lang="ts">
  import { api, message, type Replaced } from './api'
  import { Button } from './lib/ui'
  import { allowable, findingKind, findingPlace, replacedLine } from './refusal'
  import { workspace as ws } from './workspace.svelte'

  // One quiet line for what the server replaced on its way to a public
  // repository. Opened: the places, and Allow for the next time.
  let { replaced }: { replaced: Replaced } = $props()
  let busy = $state(false)
  let error = $state('')
  let allows = $derived(allowable(replaced))

  async function allow(key: string) {
    if (busy) return
    busy = true
    error = ''
    try { await api('/runs/' + replaced.run_id + '/github/allow', { key }) }
    catch (e) { error = message(e) }
    finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<details class="small dim">
  <summary>{replacedLine(replaced)}</summary>
  <ul>
    {#each replaced.findings as finding, i (i)}
      <li>
        <div><code>{findingPlace(finding)}</code><span>{findingKind(finding)}</span></div>
        {#if replaced.can_allow && finding.key && allows.has(i)}
          <Button size="sm" variant="quiet" title={'Send this value to ' + replaced.repository + ' as it is from now on'}
            aria-label={'Allow ' + findingPlace(finding)} disabled={busy || ws.stale} onclick={() => allow(finding.key!)}>Allow</Button>
        {/if}
      </li>
    {/each}
  </ul>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
</details>

<style>
  summary { cursor: pointer; width: fit-content }
  ul { list-style: none; margin: 8px 0 0; padding: 0; display: grid; gap: 8px }
  li { display: flex; align-items: center; justify-content: space-between; gap: 10px }
  li div { display: grid; gap: 1px; min-width: 0 }
  li :global(.btn) { flex: none }
  code { color: var(--ink); font-size: 12px; overflow-wrap: anywhere }
</style>
