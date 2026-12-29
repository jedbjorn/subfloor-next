<script lang="ts">
  import { Button, Status } from './lib/ui'
  import { linkState } from './statusMap'
  import { tick } from 'svelte'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import Gauge from '@lucide/svelte/icons/gauge'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import X from '@lucide/svelte/icons/x'
  import { historyStats, timestamp } from './api'
  import { reference } from './references'
  import { workspace as ws } from './workspace.svelte'
  import HelperReceipt from './HelperReceipt.svelte'
  import FamilyRefresh from './FamilyRefresh.svelte'
  import RepoLink from './RepoLink.svelte'
  import { now as serverNow } from './clock.svelte'
  import { currentUsage } from './usage'
  import { models, providers, workloads, type FamilyRefresh as RefreshReceipt } from './models.svelte'

  let { showUsage }: { showUsage: boolean } = $props()
  let open = $state(false)
  let trigger = $state<HTMLButtonElement>()
  let connection = $derived(ws.connected ? 'Connected to Subfloor' : 'Reconnecting to Subfloor')
  let refreshed = $state.raw<RefreshReceipt>()
  let now = $derived(serverNow())
  let reserve = $derived(ws.data?.reserve ?? 90)
  let cache = $derived(models.data?.cache)
  let recent = $derived(models.data?.recent ?? [])
  let last = $derived(ws.runs.at(-1))
  let helpers = $derived((ws.route.review ? ws.linkedRuns.find(run => run.id === ws.route.review) : last)?.mixed_helpers)
  let history = $derived(historyStats(last?.context_stats))
  let compacted = $derived(showUsage && (history?.native_compacted || !!history?.compacted))
  let description = $derived(connection + (compacted ? ' · History compacted' : ''))
  let rows = $derived.by(() => {
    const reported = cache?.data?.windows ?? []
    const regular = [300, 10080].map(minutes =>
      reported.find(w => w.bucket === 'codex' && w.minutes === minutes)
      ?? { bucket: 'codex', minutes, used: null, reset: null })
    return [...regular, ...reported.filter(w => !regular.includes(w))]
  })

  $effect(() => { if (showUsage) void models.read() })
  function dock(dialog: HTMLDialogElement) {
    refreshed = undefined
    dialog.showModal()
    if (showUsage) void models.read()
    return () => dialog.close()
  }
  async function close() {
    open = false
    await tick()
    if (!open && trigger?.isConnected) trigger.focus()
  }

  function duration(ms: number) {
    const minutes = Math.floor(ms / 60000)
    if (minutes < 1) return 'Under 1m'
    if (minutes < 60) return minutes + 'm'
    const hours = Math.floor(minutes / 60)
    if (hours < 24) return hours + 'h ' + minutes % 60 + 'm'
    return Math.floor(hours / 24) + 'd ' + hours % 24 + 'h'
  }

  /** Whose weekly window it is: `seven_day_opus` is Opus' own. */
  function family(bucket: string) {
    const name = /^seven_day_([a-z]+)$/.exec(bucket)?.[1]
    return name ? ' · ' + name[0].toUpperCase() + name.slice(1) : ''
  }

  function period(minutes: number | null) {
    if (!minutes) return 'Unknown'
    if (minutes === 10080) return 'Weekly'
    if (minutes % 60 === 0) return minutes / 60 + '-hour'
    return minutes + '-minute'
  }

  function count(n?: number | null) { return n == null ? 'Unknown' : n.toLocaleString() }

  /** Where each provider shows the same limits itself. */
  const usagePages = { codex: 'https://chatgpt.com/settings/usage?tab=overview', claude: 'https://claude.ai/new#settings/usage' }
</script>

{#snippet connectionIndicator()}
  <span class="row connection" role="status" title={connection} aria-label="Subfloor connection">
    <Status state={linkState(ws.connected)} label={ws.connected ? 'Connected' : 'Reconnecting'} size="dense" written/>
  </span>
{/snippet}

<button class={['icon', { compacted, reconnecting: !ws.connected }]} aria-label="Status" aria-expanded={open}
  aria-haspopup="dialog" aria-describedby={!open ? 'connection-status' : undefined}
  title={'Status · ' + description}
  bind:this={trigger} onclick={() => open = true}><Gauge size={18}/></button>

{#if !open}
  <span id="connection-status" class="connection-description" role="status">{description}</span>
{:else}
  <dialog {@attach dock} aria-label="Status"
    oncancel={e => { e.preventDefault(); void close() }}
    onpointerdown={e => { if (e.target === e.currentTarget) { e.preventDefault(); void close() } }}>
    <div class="sheet">
      <div class="row heading">
        <Gauge size={18} class="accent"/>
        <div class="grow title">
          <h2>Status</h2>
          {#if showUsage}{@render connectionIndicator()}{/if}
        </div>
        <button class="icon" aria-label="Close" onclick={close}><X size={18}/></button>
      </div>
      <div class="body">
        {#if showUsage}
          <section>
            <div class="row wrap">
              <h3 class="grow">Your usage limits</h3>
                <Button size="sm" disabled={models.refreshing} onclick={async () => { refreshed = await models.refresh() }}
                  title="Check models, limits and followed presets">
                  <RefreshCw size={13} class={models.refreshing ? 'spin' : ''}/>
                  {models.refreshing ? 'Checking…' : 'Refresh'}
                </Button>
            </div>
            {#each [models.error, ...models.refreshIssues].filter(Boolean) as issue}
              <p class="alert age" role="alert">{issue}</p>
            {/each}
            <FamilyRefresh result={refreshed} previous={models.data?.family_refresh}/>
            <p class="small dim age">
              {#if cache?.checked_at}
                <span title={timestamp(cache.checked_at, true)}>Codex list from {duration(now - Date.parse(cache.checked_at)).toLowerCase()} ago</span>
                · {cache.data?.models.length || 'No'} cached {cache.data?.models.length === 1 ? 'model' : 'models'}
              {:else}
                No cached Codex models
              {/if}
            </p>
            <table aria-label="Provider rate limits">
              <thead><tr><th>Limit</th><th>Resets</th><th>Used</th></tr></thead>
              <tbody>
                {#each rows as row}
                  {const value = $derived(currentUsage(row, now, reserve))}
                  <tr>
                    <td>
                      <small class="dim">
                        {#if row.provider === 'claude'}
                          <a href={usagePages.claude} target="_blank" rel="noopener noreferrer">Claude Code <ExternalLink size={13} aria-hidden="true"/></a>{family(row.bucket)}
                        {:else if row.bucket === 'codex'}
                          <a href={usagePages.codex} target="_blank" rel="noopener noreferrer">Codex <ExternalLink size={13} aria-hidden="true"/></a>
                        {:else}{row.bucket}{/if}
                      </small><br/><span>{period(row.minutes)}</span>
                    </td>
                    <td title={row.reset ? new Date(row.reset * 1000).toLocaleString() : ''}>
                      {row.reset && row.reset * 1000 > now ? duration(row.reset * 1000 - now) : 'Unknown'}
                    </td>
                    <td class={{ warn: value != null && value >= 75 && value < reserve, bad: value != null && value >= reserve }}>
                      {#if value != null}
                        <span>{value.toLocaleString()}%</span>
                        <div class="meter"><div style:width={value + '%'}></div></div>
                      {:else}
                        <span>Unknown</span>
                        {#if row.used != null}<small class="dim">Last {row.used.toLocaleString()}%</small>{/if}
                      {/if}
                      {#if row.checked_at}
                        <time class="dim" datetime={row.checked_at} title={timestamp(row.checked_at, true)}>
                          {duration(now - Date.parse(row.checked_at))} ago
                        </time>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
            {#if rows.some(r => (currentUsage(r, now, reserve) ?? 0) >= reserve)}
              <p class="small bad">{reserve}% reached. New turns may use your fallback.</p>
            {/if}
            {#if !rows.some(row => row.provider === 'claude')}
              <p class="small dim">Claude Code limits · Unknown</p>
            {/if}
            {#if models.data?.opencode}
              <p class="small dim age"><strong>OpenCode limits · Unavailable</strong><br/>
                {#if models.data.opencode.status === 'configured'}
                  No automatic fallback.
                {:else}
                  Check Settings → Connections.
                {/if}
              </p>
            {/if}
          </section>
          {#if helpers}
            <section>
              <h3>{ws.route.review ? 'Selected Build' : 'Latest turn'} · Subagent usage</h3>
              <div class="age"><HelperReceipt receipt={helpers} open/></div>
            </section>
          {/if}
          <section>
            <h3>Your recent usage</h3>
            {#if recent.length}
              <p class="small dim age">Last {recent.length} finished {recent.length === 1 ? 'turn' : 'turns'} · reported tokens</p>
              {#each recent as run}
                <article class="small">
                  <div class="row">
                    <strong class="grow">{run.project} · {run.role}{run.step?.startsWith('unit')
                      ? ' ' + reference({ number: Number(run.step.slice(4)), title: run.unit_title }, 'unit') : ''} · {providers[run.provider]}</strong>
                    <time class="dim" title={timestamp(run.finished_at, true)}>{timestamp(run.finished_at)}</time>
                  </div>
                  <p class="dim">{run.workload ? workloads[run.workload] : 'Legacy'} · Requested {run.requested_model ?? 'default model'}{run.provider === 'opencode' && !run.requested_effort ? '' : ' · ' + (run.requested_effort ?? 'default') + ' effort'}</p>
                  {#if run.route_reason}<p class="dim">{run.route_reason}</p>{/if}
                  <p class="dim">Reported · {run.usage?.model ?? 'Unknown'}{run.usage?.effort ? ' · ' + run.usage.effort : ''}</p>
                  <dl>
                    <div><dt>Input</dt><dd>{count(run.usage?.input_tokens)}</dd></div>
                    <div><dt>Cached input</dt><dd>{count(run.usage?.cached_input_tokens)}</dd></div>
                    <div title={'Reasoning tokens · ' + count(run.usage?.reasoning_output_tokens)}><dt>Output</dt><dd>{count(run.usage?.output_tokens)}</dd></div>
                  </dl>
                </article>
              {/each}
            {:else}
              <p class="small dim age">No token counts reported yet.</p>
            {/if}
          </section>
        {:else}
          <section class="row">
            <h3 class="grow">Subfloor connection</h3>
            {@render connectionIndicator()}
          </section>
        {/if}
      </div>
      {#if showUsage && ws.project}
        <section class="project-repo row" aria-label="Project repository">
          <strong class="grow truncate" title={ws.project.name}>{ws.project.name}</strong>
          <RepoLink project={ws.project}/>
        </section>
      {/if}
    </div>
  </dialog>
{/if}

<style>
  .compacted, .reconnecting { position: relative }
  .compacted::after, .reconnecting::after { content: ''; position: absolute; top: 4px; right: 3px; width: 6px; height: 6px; border-radius: 50%; background: var(--amber) }
  .icon.reconnecting { color: var(--amber) }
  .connection-description { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap }
  .connection { flex: none; color: var(--dim); font-size: 12px; gap: 7px; white-space: nowrap }
  dialog {
    position: fixed; inset: 0; padding: 0; margin: 0 0 0 auto;
    border: 0; border-left: 1px solid var(--edge);
    background: var(--bg); color: var(--ink); box-shadow: var(--shadow);
    width: min(var(--drawer-width),100vw); max-width: 100vw; height: 100dvh; max-height: 100dvh;
  }
  dialog::backdrop { background: rgb(5 6 8 / .34) }
  .sheet { display: flex; flex-direction: column; height: 100% }
  .heading { padding: 13px 15px 13px 20px; border-bottom: 1px solid var(--line) }
  .title { display: flex; align-items: center; gap: 10px }
  .body { flex: 1; display: flex; flex-direction: column; gap: 22px; padding: 18px 20px 30px; overflow: auto; overscroll-behavior: contain }
  .project-repo {
    flex: none; max-height: 30%; overflow: auto; padding: 10px 20px max(10px,env(safe-area-inset-bottom));
    background: var(--panel); border-top: 1px solid var(--line); font-size: 13px
  }
  .age { margin: 5px 0 12px }
  section + section { border-top: 1px solid var(--line); padding-top: 20px }
  table { width: 100%; text-align: left; border-collapse: collapse; margin-bottom: 13px; table-layout: fixed; font-size: 12px }
  th { color: var(--dim); font-size: 11px; font-weight: 500; background: var(--panel) }
  th, td { padding: 9px 7px; border-bottom: 1px solid var(--line); overflow-wrap: anywhere }
  td { font-variant-numeric: tabular-nums }
  td time, td:last-child small { display: block; font-size: 11px }
  td a { font-weight: 600; text-decoration: none; white-space: nowrap }
  td a:hover { text-decoration: underline }
  td a :global(svg) { vertical-align: -2px }
  .meter + time { margin-top: 3px }
  th:last-child, td:last-child { text-align: right }
  article { overflow-wrap: anywhere }
  article + article { border-top: 1px solid var(--line); padding-top: 15px; margin-top: 15px }
  dl { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); margin: 8px 0 0; background: var(--panel); padding: 8px; border-radius: 8px }
  dt { color: var(--dim); font-size: 11px }
  dd { margin: 0; font-weight: 500; font-variant-numeric: tabular-nums }
  .meter { width: 100%; height: 3px; margin-top: 4px; background: var(--edge); border-radius: 2px; overflow: hidden }
  .meter div { height: 100%; background: currentColor }
  @media (max-width: 400px) {
    .title { flex-direction: column; align-items: flex-start; gap: 2px }
    .body { padding: 14px }
    th, td { padding: 9px 3px }
  }
</style>
