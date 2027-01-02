<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import { Card, Status } from './lib/ui'
  import History from '@lucide/svelte/icons/history'
  import { historyStats } from './api'
  import { workspace as ws } from './workspace.svelte'

  let last = $derived(ws.data?.chat_dispatch)
  let history = $derived(historyStats(last?.context_stats))
  let omitted = $derived(history?.omitted ?? 0)
</script>

<Card as="section" class="history-settings">
  <h2 class="row"><History size={18} class="accent"/> Chat history</h2>
  <p class="small dim">Long chats compact automatically. Your full chat stays saved. <HelpLink page="models" section="history-and-provider-changes" label="What a new session receives"/></p>
  {#if last}
    <div class="dispatch small">
      <div class="row wrap">
        <h3 class="grow">Selected chat</h3>
        <button class="link" onclick={() => ws.navigate({ tab: 'Chats' })}>View chat</button>
      </div>
      <p class="dim truncate" title={last.title}>{last.title}</p>
      {#if history}
        <strong>{last.has_units ? 'Initial DEV' : 'Last dispatch'} · {history.resumed ? 'Native session resumed' : 'Fresh session'}</strong>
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
  .dispatch { display: grid; gap: 5px; border-top: 1px solid var(--line); padding-top: 12px; font-variant-numeric: tabular-nums }
  progress { width: 100%; height: 7px; accent-color: var(--accent) }
</style>
