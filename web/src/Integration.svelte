<script lang="ts">
  // The saved dev check on the commit the host merged. The merge starts it.
  import { Status, Stop } from './lib/ui'
  import { integrationState } from './statusMap'
  import { api, ApiError, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { statuses, type Check } from './integration'
  import IntegrationProof from './IntegrationProof.svelte'

  let { runId }: { runId: string } = $props()
  let path = $derived('/runs/' + runId + '/acceptance')
  let checks = $state.raw<Check[]>([])
  let latest = $derived(checks[0])
  let active = $derived(latest?.status === 'queued' || latest?.status === 'running')
  let busy = $state(false)
  let error = $state('')
  let readError = $state('')
  let history = $state(false)

  $effect(() => {
    ws.receivedAt
    if (busy || ws.stale) return
    const controller = new AbortController()
    api<{ checks: Check[] }>(path, undefined, AbortSignal.any([controller.signal, AbortSignal.timeout(15000)]))
      .then(next => { if (!controller.signal.aborted) { checks = next.checks; readError = '' } })
      .catch(e => { if (!controller.signal.aborted && !(e instanceof ApiError && e.status === 404)) readError = message(e) })
    return () => controller.abort()
  })

  async function stop() {
    busy = true
    error = ''
    try {
      checks = (await api<{ checks: Check[] }>(path + '/cancel', { id: latest.id }, AbortSignal.timeout(20000))).checks
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
</script>

{#if error || readError}<p class="alert" role="alert">{error || readError}</p>{/if}
{#if latest}
  <section class="block" aria-label="Check after the merge">
    <div class="row wrap">
      <div class="grow" role="status">
        <h3>
          <Status state={integrationState(latest, active, ws.stale)} size="heading" live={false} decorative/>
          {latest.stale ? 'Historical · ' : ''}{statuses[latest.status]}
        </h3>
        {const when = $derived(latest.finished_at ?? latest.created_at)}
        <time class="dim small" datetime={when}>{timestamp(when, true)}</time>
      </div>
      {#if active}
        <Stop size="field" label="Cancel check" stopping={latest.cancel_requested} disabled={busy || ws.stale} onclick={stop}/>
      {/if}
    </div>
    <IntegrationProof check={latest}/>
    {#if checks.length > 1}
      <details bind:open={history}>
        <summary>Earlier checks · {checks.length - 1}</summary>
        {#if history}
          {#each checks.slice(1) as check (check.id)}
            <details class="earlier">
              <summary>{statuses[check.status]} · <code>{check.commit.slice(0, 10)}</code> · {timestamp(check.finished_at ?? check.created_at, true)}</summary>
              <div class="block"><IntegrationProof {check}/></div>
            </details>
          {/each}
        {/if}
      </details>
    {/if}
  </section>
{/if}

<style>
  .block { display: grid; grid-template-columns: minmax(0, 1fr); gap: 9px }
  h3:not(.good,.warn,.bad,.accent) { color: var(--ink) }
  summary { cursor: pointer; color: var(--accent) }
  .earlier { border-top: 1px solid var(--line); padding-top: 9px }
  .earlier, .earlier .block { margin-top: 10px }
</style>
