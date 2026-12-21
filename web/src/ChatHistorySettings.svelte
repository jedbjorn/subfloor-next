<script lang="ts">
  import { Card, Status } from './lib/ui'
  import History from '@lucide/svelte/icons/history'
  import { api, historyStats, message } from './api'
  import { workspace as ws } from './workspace.svelte'

  let last = $derived(ws.runs.at(-1))
  let history = $derived(historyStats(last?.context_stats))
  let omitted = $derived(history?.omitted ?? 0)
  let saving = $state(false)
  let error = $state('')

  async function changeBudget(field: HTMLSelectElement) {
    const previous = ws.data!.preferences.history_kib
    error = ''
    saving = true
    try {
      await api('/preferences', { history_kib: Number(field.value) })
      await ws.refresh()
    } catch (e) {
      field.value = String(ws.data?.preferences.history_kib ?? previous)
      error = message(e)
    } finally { saving = false }
  }
</script>

<Card as="section" class="history-settings">
  <h2 class="row"><History size={18} class="accent"/> Chat history</h2>
  <label class="row wrap">
    <span class="grow">History budget</span>
    <select aria-label="History budget" disabled={saving}
      value={ws.data!.preferences.history_kib} onchange={e => changeBudget(e.currentTarget)}>
      {#each [64,128,256,512] as size}<option value={size}>{size} KB</option>{/each}
    </select>
  </label>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
  <p class="small dim">Your budget applies across projects and limits what new sessions receive. Your full chat stays saved.
  </p>
  {#if ws.thread}
    <div class="dispatch small">
      <div class="row wrap">
        <h3 class="grow">Selected chat</h3>
        <button class="link" onclick={() => ws.navigate({ tab: 'Chats' })}>View chat</button>
      </div>
      <p class="dim truncate" title={ws.thread.title}>{ws.thread.title}</p>
      {#if history}
        <strong>{last?.delivery?.units?.length ? 'Initial DEV' : 'Last dispatch'} · {history.resumed ? 'Native session resumed' : 'Fresh session'}</strong>
        {#if !history.resumed}
          <div class="row">
            <span class="grow">{history.switched ? 'Lead switched' : 'Shared history'}</span>
            <span title={history.bytes.toLocaleString() + ' bytes'}>
              {(history.bytes / 1024).toLocaleString(undefined, {maximumFractionDigits: 2})} / {history.budget / 1024} KB
            </span>
          </div>
          <progress aria-label="History bytes used at last dispatch" value={history.bytes} max={history.budget}></progress>
          <span>{history.turns} prior {history.turns === 1 ? 'turn' : 'turns'} · {history.compacted - omitted} excerpted · {omitted} omitted</span>
        {/if}
        <div class="row"><span class="grow">Native compaction</span>
          {#if history.native_compacted}<Status state="warning" label="Reported" size="dense" written/>{:else}<span>None reported</span>{/if}
        </div>
        <div class="row"><span class="grow">Cached input tokens</span><strong>{last?.cached_input_tokens?.toLocaleString() ?? 'Unknown'}</strong></div>
      {:else}
        <p class="dim">Last dispatch · Unknown</p>
      {/if}
    </div>
  {:else}
    <p class="small dim">Select a chat to inspect its last dispatch here. Individual turn details also show history and compaction.</p>
  {/if}
</Card>

<style>
  :global(.history-settings) { display: grid; gap: 12px; padding: var(--panel-padding) }
  select { width: auto; font-size: 13px; padding: 6px 9px }
  .dispatch { display: grid; gap: 5px; border-top: 1px solid var(--line); padding-top: 12px; font-variant-numeric: tabular-nums }
  progress { width: 100%; height: 7px; accent-color: var(--accent) }
</style>
