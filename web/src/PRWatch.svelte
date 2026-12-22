<script lang="ts">
  import { Status } from './lib/ui'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { checksLine, clock, heartbeat, notes, problemLine, type Line, type PullWatch } from './prWatch'

  // What the server last read of the PR it opened, and Check now.
  let { runId, watch, onchange }: { runId: string; watch: PullWatch; onchange: (next: PullWatch) => void } = $props()
  let busy = $state(false)
  let error = $state('')
  let checks = $derived(watch.state === 'open' ? checksLine(watch) : undefined)
  let problem = $derived(problemLine(watch))
  let facts = $derived(notes(watch))

  async function check() {
    if (busy) return
    busy = true
    error = ''
    try {
      onchange(await api<PullWatch>('/runs/' + runId + '/github/watch', {}, AbortSignal.timeout(90000)))
    } catch (e) {
      error = message(e)
    } finally {
      busy = false
    }
  }
</script>

{#snippet line(item: Line)}
  {#if item.state}<Status state={item.state} label={item.label} size="dense" written/>{:else}<span>{item.label}</span>{/if}
{/snippet}

<div class="watch" aria-label="Pull request checks">
  {#if checks}<p class="row">{@render line(checks)}</p>{/if}
  {#each facts as fact}<p class="row">{@render line(fact)}</p>{/each}
  {#if problem}<p class="row" role="status">{@render line(problem)}</p>{/if}
  <p class="row wrap dim small">
    <span title={watch.checked_at ? new Date(watch.checked_at).toLocaleString() : undefined}>{heartbeat(watch)}</span>
    {#if watch.state === 'open' && watch.next_check_at && !problem}<span>· Next {clock(watch.next_check_at)}</span>{/if}
    <button class="link" onclick={check} disabled={busy || ws.stale}>
      <RefreshCw size={13}/>{busy ? 'Checking…' : 'Check now'}
    </button>
  </p>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
</div>

<style>
  .watch { display: grid; grid-template-columns: minmax(0, 1fr); gap: 4px }
  p.row { gap: 6px; align-items: center; margin: 0 }
  .link { display: inline-flex; align-items: center; gap: 4px; min-height: 28px }
</style>
