<script module lang="ts">
  export type Storage = { bytes: number; limit: number; kept_bytes: number; kept_limit: number }
  type Disk = Storage & {
    checked_at: string; database_bytes: number | null; state_available_bytes: number | null; test_file_bytes: number
    count: number; kept_count: number; next_expiry: string | null
    due_bytes: number; due_count: number; day_bytes: number; day_count: number
    later_bytes: number; later_count: number
    worktrees: {
      count: number; measured: number; bytes: number; partial: boolean
      largest: { conversation_id: string; title: string; bytes: number; partial: boolean }[]
    }
  }

  // Warn while there is still room for a few more files.
  const mib = 1024 * 1024
  function warnings(disk: Disk) {
    return [
      disk.state_available_bytes !== null && disk.state_available_bytes < 64 * mib && 'Under 64 MiB free on the state volume.',
      disk.bytes >= disk.limit ? 'Output limit reached.'
        : disk.limit - disk.bytes < 64 * mib && 'Under 64 MiB left for outputs.',
      disk.kept_bytes >= disk.kept_limit ? 'Keep limit reached.'
        : disk.kept_limit - disk.kept_bytes < 32 * mib && 'Under 32 MiB left for Keep.',
    ].filter(Boolean)
  }
</script>

<script lang="ts">
  import { onDestroy } from 'svelte'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Dialog from './Dialog.svelte'
  import { api, ApiError, timestamp } from './api'
  import { workLabel } from './delivery'
  import { fileDate, fileSize } from './output'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Status } from './lib/ui'

  let { update }: { update: (usage: Storage) => void } = $props()
  const project = ws.project!.id
  let request: AbortController | undefined
  let busy = $state(false)
  let exact = $state(false)
  let report = $state.raw<Disk>()
  let error = $state('')

  function close() {
    request?.abort()
    busy = false
    report = undefined
    error = ''
  }
  onDestroy(close)

  async function check() {
    if (busy) return
    const { signal } = request = new AbortController()
    busy = true
    error = ''
    try {
      const disk = await api<Disk>('/outputs/disk', { project_id: project },
        AbortSignal.any([signal, AbortSignal.timeout(15000)]))
      if (signal.aborted) return
      report = disk
      const { bytes, limit, kept_bytes, kept_limit } = disk
      update({ bytes, limit, kept_bytes, kept_limit })
    } catch (e) {
      if (signal.aborted) return
      report = undefined
      error = e instanceof ApiError && e.status === 409
        ? 'A disk check is running. Refresh shortly.'
        : 'Disk check failed. Check access and refresh.'
    } finally { if (!signal.aborted) busy = false }
  }
  function kept() {
    ws.navigate({ tab: 'Docs', outputs: '1' })
    // Use the same entry state as returning from the output viewer.
    history.replaceState({ outputFilters: { status: 'kept', sort: 'size' } }, '')
  }
</script>

<Button aria-haspopup="dialog" onclick={check}>Check disk usage</Button>

{#snippet size(bytes: number | null, partial = false)}
  <span class="size">
    {#if partial && bytes !== null}<Status state="warning" label="Partial" size="dense" written/> · {/if}
    {#if bytes === null}
      <span class="dim">Unknown</span>
    {:else}
      <span title={bytes.toLocaleString() + ' bytes'}>{exact ? bytes.toLocaleString() + ' B' : fileSize(bytes)}</span>
    {/if}
  </span>
{/snippet}

{#if busy || error || report}
  <Dialog title="Disk usage" {close}>
    {#snippet actions()}
      <button class="icon" aria-label="Refresh disk usage" title="Refresh disk usage" disabled={busy} onclick={check}>
        <RefreshCw size={15} class={busy ? 'spin' : ''}/>
      </button>
    {/snippet}
    {#if busy}
      <p class="dim" role="status">Checking disk usage…</p>
    {:else if error}
      <p class="alert" role="alert">{error}</p>
    {:else if report}
      {const disk = $derived(report)}
      {const trees = $derived(disk.worktrees)}
      {const alerts = $derived(warnings(disk))}
      <div class="fields report">
        <div class="row wrap">
          <time class="dim small" datetime={disk.checked_at} title={timestamp(disk.checked_at, true)} role="status">
            Checked {fileDate(disk.checked_at)}
          </time>
          <button class="link" onclick={() => exact = !exact}>{exact ? 'Compact sizes' : 'Show bytes'}</button>
        </div>
        {#if alerts.length}
          <div class="warn small" role="alert">
            {#each alerts as alert}<p>{alert}</p>{/each}
          </div>
        {/if}
        <section aria-label="Server disk space">
          <div class="row"><strong>Free on state volume</strong>{@render size(disk.state_available_bytes)}</div>
          <div>
            <div class="row"><span>PostgreSQL on disk</span>{@render size(disk.database_bytes)}</div>
            <p class="dim small">Includes outputs. PostgreSQL can reuse space after expiry without shrinking.</p>
          </div>
          <div class="row"><span>Test files</span>{@render size(disk.test_file_bytes)}</div>
          <div>
            <div class="row">
              <span>Worktree files <small class="dim">{trees.measured} of {trees.count} measured</small></span>
              {@render size(trees.count && !trees.measured ? null : trees.bytes, trees.partial)}
            </div>
            {#if trees.partial}<p class="dim small">Some files or worktrees were skipped.</p>{/if}
          </div>
        </section>
        <section aria-label="Server outputs">
          <table>
            <thead>
              <tr><th scope="col">Server outputs</th><th scope="col">Files</th><th scope="col">Size</th></tr>
            </thead>
            <tbody>
              <tr><th scope="row">Expired, awaiting cleanup</th><td>{disk.due_count}</td><td>{@render size(disk.due_bytes)}</td></tr>
              <tr><th scope="row">Next 24 hours</th><td>{disk.day_count}</td><td>{@render size(disk.day_bytes)}</td></tr>
              <tr><th scope="row">Later</th><td>{disk.later_count}</td><td>{@render size(disk.later_bytes)}</td></tr>
              <tr><th scope="row">Kept <small class="dim">{fileSize(disk.kept_limit)} limit</small></th>
                <td>{disk.kept_count}</td><td>{@render size(disk.kept_bytes)}</td></tr>
            </tbody>
            <tfoot>
              <tr><th scope="row">All outputs <small class="dim">{fileSize(disk.limit)} limit</small></th>
                <td>{disk.count}</td><td>{@render size(disk.bytes)}</td></tr>
            </tfoot>
          </table>
          <p class="dim small">Next expiry · {disk.next_expiry ? fileDate(disk.next_expiry) : 'None scheduled'}</p>
        </section>
        <section aria-label="My storage in this project">
          <div class="row wrap">
            <h3>{ws.project!.name}</h3>
            <Button onclick={kept}>My kept outputs</Button>
          </div>
          {#if trees.largest.length}
            <h4 class="small dim">My largest worktrees</h4>
            {#each trees.largest as tree (tree.conversation_id)}
              {const thread = $derived(ws.data?.conversations.find(t => t.id === tree.conversation_id))}
              <div class="row">
                <a href={'?tab=chats&project=' + project + '&conversation=' + tree.conversation_id} onclick={e => {
                  if (e.button || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
                  e.preventDefault()
                  ws.openThread(tree.conversation_id)
                }}>
                  {#if thread?.work_ref}{workLabel(thread)}{/if}
                  {#if !thread?.work_ref?.title.startsWith(tree.title)}
                    <span class={{ chat: !!thread?.work_ref }}>Chat · {tree.title || 'Untitled'}</span>
                  {/if}
                </a>
                {@render size(tree.bytes, tree.partial)}
              </div>
            {/each}
          {/if}
        </section>
      </div>
    {/if}
  </Dialog>
{/if}

<style>
  .report { font-size: 13px; gap: 14px; overflow-wrap: anywhere; font-variant-numeric: tabular-nums }
  .row { justify-content: space-between }
  .size { text-align: right }
  .row .size { flex: none; max-width: 52% }
  .row .size:has(:global(.st-written)) { max-width: 62% }
  .chat { display: block; color: var(--dim); font-size: 12px }
  .row small, th small { margin-left: 5px; font-weight: 400 }
  section { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px }
  section + section { border-top: 1px solid var(--line); padding-top: 12px }
  table { width: 100%; border-collapse: collapse; text-align: right }
  th, td { padding: 3px 0 3px 8px }
  th:not(:first-child), td { white-space: nowrap }
  th:first-child { padding-left: 0; text-align: left }
  tbody th { font-weight: 400 }
  tfoot { border-top: 1px solid var(--line); font-weight: 600 }
  @media (max-width: 480px) {
    .row small, th small { display: block; margin: 0 }
  }
</style>
